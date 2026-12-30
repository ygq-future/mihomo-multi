//! Never-disconnect (Auto-Heal) watchdog and same-region candidate replacement coordinator.
//!
//! When an enabled port listener opts into `auto_heal` and all of its configured nodes
//! (both primary and backup, or primary alone when no backup is set) are confirmed
//! unreachable while the host network is online, this module runs a bounded-concurrency
//! latency test across all eligible same-region nodes from enabled subscriptions, ranks
//! reachable nodes by composite latency + traffic-multiplier score, and hot-reloads the
//! winning node onto the listener via Mihomo's REST API.

use crate::core::kernel_engine::KernelEngine;
use crate::core::node_region::{
    REGION_OTHER, ScoredNodeCandidate, extract_region_code, parse_node_multiplier, score_node_candidate,
    sort_scored_candidates,
};
use crate::core::port_router::PortChangeEvent;
use crate::error::AppError;
use crate::models::{
    FIXED_DIRECT_PORT_ID, PortAutoHealEvent, PortAutoHealStatusEvent, PortMapping, ProfileItem, ProxyNode,
};
use crate::state::AppState;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::Emitter;
use tokio::sync::{Notify, Semaphore};
use tracing::{debug, info, warn};

/// Periodic cadence of the background auto-heal watchdog.
pub const AUTO_HEAL_WATCHDOG_TICK: Duration = Duration::from_secs(15);

/// Per-port cooldown after a full same-region heal attempt (prevents repeated full-region
/// speedtest storms when an entire region is temporarily unreachable).
const PORT_HEAL_COOLDOWN: Duration = Duration::from_secs(60);

/// Maximum concurrent Mihomo delay probes during a same-region speedtest.
const AUTO_HEAL_PROBE_CONCURRENCY: usize = 10;

/// Built-in connectivity probe URLs matching `commands.rs` and the frontend preset list.
const BUILTIN_TEST_URLS: [&str; 4] = [
    "http://cp.cloudflare.com/generate_204",
    "http://www.google.com/generate_204",
    "http://captive.apple.com/hotspot-detect.html",
    "http://www.msftconnecttest.com/connecttest.txt",
];

const MAX_CONFIRM_URLS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionCandidate {
    pub profile_id: String,
    pub profile_name: String,
    pub node_name: String,
    pub runtime_name: String,
}

#[derive(Default)]
struct AutoHealRuntimeState {
    /// Port IDs currently executing a full-region heal pass.
    healing_ports: HashSet<String>,
    /// Timestamp of the last full-region heal attempt per port ID.
    last_heal_attempt: HashMap<String, Instant>,
    /// Timestamp of the last live reachability check per port ID.
    last_health_check: HashMap<String, Instant>,
}

/// Coordinates per-port auto-heal state, cooldowns, wake-ups, and background sweeps.
pub struct AutoHealCoordinator {
    runtime: Mutex<AutoHealRuntimeState>,
    wakeup: Notify,
}

impl Default for AutoHealCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoHealCoordinator {
    #[must_use]
    pub fn new() -> Self {
        Self {
            runtime: Mutex::new(AutoHealRuntimeState::default()),
            wakeup: Notify::new(),
        }
    }

    /// Signals the background watchdog to inspect auto-heal ports without waiting for the next tick.
    pub fn notify_check(&self) {
        self.wakeup.notify_one();
    }

    /// Clears cooldown and last-check timestamps for a port (e.g. after toggling `auto_heal`
    /// or saving an updated mapping).
    pub fn clear_port_cooldown(&self, mapping_id: &str) {
        let mut guard = self.runtime.lock();
        guard.last_heal_attempt.remove(mapping_id);
        guard.last_health_check.remove(mapping_id);
    }

    /// Spawns the long-lived background watchdog loop on Tauri's async runtime.
    pub fn spawn_watchdog(self: Arc<Self>, state: AppState) {
        tauri::async_runtime::spawn(async move {
            // Brief startup grace period so initial Mihomo start & runtime config sync finish first.
            tokio::time::sleep(Duration::from_secs(8)).await;

            let mut ticker = tokio::time::interval(AUTO_HEAL_WATCHDOG_TICK);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            loop {
                tokio::select! {
                    _ = ticker.tick() => {}
                    () = self.wakeup.notified() => {
                        // Small coalesce delay so rapid burst updates settle before probing.
                        tokio::time::sleep(Duration::from_millis(300)).await;
                    }
                }
                self.sweep_once(&state).await;
            }
        });
    }

    /// Inspects all enabled `auto_heal` listeners once and heals any port whose primary
    /// (and configured backup, if any) are both confirmed unreachable.
    pub async fn sweep_once(&self, state: &AppState) {
        if !state.engine.get_status().running {
            return;
        }

        let eligible_mappings: Vec<PortMapping> = state
            .port_router
            .get_port_mappings()
            .into_iter()
            .filter(is_auto_heal_eligible)
            .collect();

        if eligible_mappings.is_empty() {
            return;
        }

        // Never replace nodes while the host has no internet connectivity.
        if !state.network_monitor.check_now().await.online {
            return;
        }

        let (test_url, timeout_ms, check_interval) = {
            let cfg = state.config.read();
            let interval_secs = u64::from(cfg.fallback_interval.clamp(15, 60));
            (cfg.test_url.clone(), cfg.timeout_ms, Duration::from_secs(interval_secs))
        };

        let profiles = state.profile_manager.get_profiles();
        let profile_map: HashMap<String, ProfileItem> = profiles.into_iter().map(|p| (p.id.clone(), p)).collect();

        for mapping in eligible_mappings {
            if self.is_in_cooldown_or_healing(&mapping.id) {
                continue;
            }

            let primary_runtime = runtime_name_for(&mapping.profile_id, &mapping.node_name, &profile_map);
            let primary_profile_enabled = profile_map.get(&mapping.profile_id).is_some_and(|p| p.enabled);
            let primary_exists =
                primary_profile_enabled && state.profile_manager.has_node(&mapping.profile_id, &mapping.node_name);

            let due_for_check = self
                .should_probe_port(&mapping, &primary_runtime, primary_exists, check_interval, state)
                .await;

            if !due_for_check {
                continue;
            }

            // Re-verify host online before probing.
            if !state.network_monitor.check_now().await.online {
                return;
            }

            self.mark_health_checked(&mapping.id);

            // Step 1: Confirm primary node availability.
            if primary_exists
                && let Some(delay) =
                    confirm_node_reachable(&state.engine, &primary_runtime, &test_url, timeout_ms).await
            {
                state.latency_probe.set_latencies_batch_throttled(
                    &[
                        (primary_runtime.clone(), Some(delay)),
                        (mapping.node_name.clone(), Some(delay)),
                    ],
                    Duration::from_secs(30),
                );
                let _ = state.port_router.update_port_latency(&mapping.id, Some(delay));
                continue;
            }

            // Step 2: If a backup node is configured, confirm whether backup is still alive.
            if let Some(fb_name) = mapping
                .fallback_node_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let fb_profile_id = mapping.fallback_profile_id.as_deref().unwrap_or(&mapping.profile_id);
                let fb_profile_enabled = profile_map.get(fb_profile_id).is_some_and(|p| p.enabled);
                let fb_exists = fb_profile_enabled && state.profile_manager.has_node(fb_profile_id, fb_name);
                if fb_exists {
                    let fb_runtime = runtime_name_for(fb_profile_id, fb_name, &profile_map);
                    if let Some(fb_delay) =
                        confirm_node_reachable(&state.engine, &fb_runtime, &test_url, timeout_ms).await
                    {
                        state.latency_probe.set_latencies_batch_throttled(
                            &[(fb_runtime, Some(fb_delay)), (fb_name.to_string(), Some(fb_delay))],
                            Duration::from_secs(30),
                        );
                        // Ensure Mihomo's fallback group engages immediately if it hasn't yet.
                        if !mapping.manual_fallback {
                            let group_name = format!("fb-{}", mapping.port);
                            let _ = state
                                .engine
                                .test_group_delay(&group_name, Some(&test_url), Some(timeout_ms))
                                .await;
                        }
                        debug!(
                            port = mapping.port,
                            fallback = fb_name,
                            fb_delay,
                            "Auto-heal skipped: primary unreachable but backup is healthy"
                        );
                        continue;
                    }
                }
            }

            // Step 3: Double-check host network online right after confirming failure so a
            // mid-probe local disconnect never triggers false node replacements.
            if !state.network_monitor.check_now().await.online {
                return;
            }

            self.heal_port(state, mapping, &test_url, timeout_ms).await;
        }
    }

    fn is_in_cooldown_or_healing(&self, mapping_id: &str) -> bool {
        let guard = self.runtime.lock();
        if guard.healing_ports.contains(mapping_id) {
            return true;
        }
        if let Some(&last) = guard.last_heal_attempt.get(mapping_id)
            && last.elapsed() < PORT_HEAL_COOLDOWN
        {
            return true;
        }
        false
    }

    fn mark_health_checked(&self, mapping_id: &str) {
        self.runtime
            .lock()
            .last_health_check
            .insert(mapping_id.to_string(), Instant::now());
    }

    async fn should_probe_port(
        &self,
        mapping: &PortMapping,
        primary_runtime: &str,
        primary_exists: bool,
        check_interval: Duration,
        state: &AppState,
    ) -> bool {
        if !primary_exists {
            return true;
        }

        // Fast-path trigger if cached latency already indicates timeout.
        let cached_primary = state
            .latency_probe
            .get_latency(primary_runtime)
            .or_else(|| state.latency_probe.get_latency(&mapping.node_name));
        if cached_primary == Some(None) {
            return true;
        }

        // Fast-path trigger if Mihomo kernel history already recorded a timeout (`delay == 0`).
        if let Ok(detail) = state.engine.get_proxy_detail(primary_runtime).await
            && detail.history.last().map(|h| h.delay) == Some(0)
        {
            return true;
        }

        let guard = self.runtime.lock();
        match guard.last_health_check.get(&mapping.id) {
            None => true,
            Some(&last) => last.elapsed() >= check_interval,
        }
    }

    async fn heal_port(&self, state: &AppState, mapping: PortMapping, test_url: &str, timeout_ms: u32) {
        let target_region = resolve_target_region(&mapping);
        if target_region == REGION_OTHER {
            warn!(
                port = mapping.port,
                node = %mapping.node_name,
                "Auto-heal skipped: unable to identify a known region for this port's node"
            );
            self.runtime
                .lock()
                .last_heal_attempt
                .insert(mapping.id.clone(), Instant::now());
            return;
        }

        // Acquire in-flight slot and stamp cooldown up front.
        {
            let mut guard = self.runtime.lock();
            if !guard.healing_ports.insert(mapping.id.clone()) {
                return;
            }
            guard.last_heal_attempt.insert(mapping.id.clone(), Instant::now());
        }

        emit_heal_status(state, &mapping.id, mapping.port, true);

        let result = self
            .execute_region_heal(state, &mapping, target_region, test_url, timeout_ms)
            .await;

        {
            let mut guard = self.runtime.lock();
            guard.healing_ports.remove(&mapping.id);
        }
        emit_heal_status(state, &mapping.id, mapping.port, false);

        if let Err(err) = result {
            warn!(port = mapping.port, error = %err, "Auto-heal execution encountered an error");
        }
    }

    async fn execute_region_heal(
        &self,
        state: &AppState,
        mapping: &PortMapping,
        target_region: &'static str,
        test_url: &str,
        timeout_ms: u32,
    ) -> Result<(), String> {
        let profiles = state.profile_manager.get_profiles();
        let all_nodes = state.profile_manager.get_all_nodes();
        let all_mappings = state.port_router.get_port_mappings();

        let candidates = collect_same_region_candidates(mapping, target_region, &profiles, &all_nodes, &all_mappings);
        if candidates.is_empty() {
            warn!(
                port = mapping.port,
                region = target_region,
                "Auto-heal found no eligible unbound same-region candidate nodes"
            );
            return Ok(());
        }

        let tested_count = candidates.len();
        info!(
            port = mapping.port,
            region = target_region,
            candidates = tested_count,
            "Auto-heal starting full same-region latency test"
        );

        let (latency_updates, mut scored) =
            probe_candidates_batch(&state.engine, candidates, test_url, timeout_ms).await;

        if !latency_updates.is_empty() {
            state
                .latency_probe
                .set_latencies_batch_throttled(&latency_updates, Duration::from_secs(5));
        }

        // Abort if host lost connectivity during the batch probe.
        if !state.network_monitor.check_now().await.online {
            return Ok(());
        }

        let available_count = scored.len();
        if scored.is_empty() {
            warn!(
                port = mapping.port,
                region = target_region,
                tested = tested_count,
                "Auto-heal completed same-region speedtest but no candidate node was reachable"
            );
            return Ok(());
        }

        sort_scored_candidates(&mut scored, &mapping.profile_id);

        for winner in scored {
            match state.port_router.apply_auto_heal_replacement(
                &mapping.id,
                &mapping.profile_id,
                &mapping.node_name,
                winner.profile_id.clone(),
                winner.node_name.clone(),
                winner.latency_ms,
            ) {
                Ok(Some(updated)) => {
                    state
                        .sync_runtime_with_event(PortChangeEvent::Saved(updated.clone()))
                        .await
                        .map_err(|e| e.to_string())?;

                    info!(
                        port = updated.port,
                        region = target_region,
                        old_node = %mapping.node_name,
                        new_node = %winner.node_name,
                        latency_ms = winner.latency_ms,
                        multiplier = winner.multiplier,
                        score = winner.score,
                        tested = tested_count,
                        available = available_count,
                        "Auto-heal switched port to best same-region node"
                    );

                    let event = PortAutoHealEvent {
                        mapping_id: updated.id.clone(),
                        port: updated.port,
                        region_code: target_region.to_string(),
                        old_node_name: mapping.node_name.clone(),
                        new_node_name: winner.node_name,
                        new_profile_id: winner.profile_id,
                        new_profile_name: winner.profile_name,
                        latency_ms: winner.latency_ms,
                        multiplier: winner.multiplier,
                        tested_count,
                        available_count,
                    };
                    if let Some(handle) = state.app_handle.read().as_ref() {
                        let _ = handle.emit("port-auto-healed", &event);
                    }
                    return Ok(());
                }
                Ok(None) => {
                    debug!(
                        port = mapping.port,
                        "Auto-heal skipped applying replacement because port mapping changed concurrently"
                    );
                    return Ok(());
                }
                Err(AppError::DuplicateNodeBinding { .. }) => {
                    // Another port claimed this candidate concurrently; try the next ranked one.
                }
                Err(err) => return Err(err.to_string()),
            }
        }

        warn!(
            port = mapping.port,
            region = target_region,
            "Auto-heal could not bind any reachable same-region candidate without violating 1:1 exclusivity"
        );
        Ok(())
    }
}

async fn probe_candidates_batch(
    engine: &KernelEngine,
    candidates: Vec<RegionCandidate>,
    test_url: &str,
    timeout_ms: u32,
) -> (Vec<(String, Option<u32>)>, Vec<ScoredNodeCandidate>) {
    let tested_count = candidates.len();
    let semaphore = Arc::new(Semaphore::new(AUTO_HEAL_PROBE_CONCURRENCY));
    let mut join_set = tokio::task::JoinSet::new();

    for cand in candidates {
        let sem = semaphore.clone();
        let eng = engine.clone();
        let url = test_url.to_string();
        join_set.spawn(async move {
            let Ok(_permit) = sem.acquire_owned().await else {
                return (cand, None);
            };
            let probe_timeout = Duration::from_millis(u64::from(timeout_ms) + 1500);
            let delay = tokio::time::timeout(
                probe_timeout,
                eng.test_delay(&cand.runtime_name, Some(&url), Some(timeout_ms)),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .filter(|&d| d > 0);
            (cand, delay)
        });
    }

    let mut latency_updates: Vec<(String, Option<u32>)> = Vec::with_capacity(tested_count * 2);
    let mut scored: Vec<ScoredNodeCandidate> = Vec::new();
    while let Some(joined) = join_set.join_next().await {
        if let Ok((cand, delay_opt)) = joined {
            latency_updates.push((cand.runtime_name.clone(), delay_opt));
            latency_updates.push((cand.node_name.clone(), delay_opt));
            if let Some(delay) = delay_opt {
                let multiplier = parse_node_multiplier(&cand.node_name);
                let score = score_node_candidate(delay, multiplier);
                scored.push(ScoredNodeCandidate {
                    profile_id: cand.profile_id,
                    profile_name: cand.profile_name,
                    node_name: cand.node_name,
                    runtime_name: cand.runtime_name,
                    latency_ms: delay,
                    multiplier,
                    score,
                });
            }
        }
    }

    (latency_updates, scored)
}

#[must_use]
pub fn is_auto_heal_eligible(mapping: &PortMapping) -> bool {
    mapping.enabled
        && mapping.auto_heal
        && mapping.id != FIXED_DIRECT_PORT_ID
        && mapping.node_name != "DIRECT"
        && mapping.residential_proxy_id.is_none()
}

#[must_use]
pub fn resolve_target_region(mapping: &PortMapping) -> &'static str {
    let primary = extract_region_code(&mapping.node_name);
    if primary != REGION_OTHER {
        return primary;
    }
    if let Some(fb) = mapping.fallback_node_name.as_deref() {
        let fb_region = extract_region_code(fb);
        if fb_region != REGION_OTHER {
            return fb_region;
        }
    }
    REGION_OTHER
}

fn runtime_name_for(profile_id: &str, node_name: &str, profiles: &HashMap<String, ProfileItem>) -> String {
    if let Some(profile) = profiles.get(profile_id) {
        format!("[{}] {}", profile.name, node_name)
    } else {
        node_name.to_string()
    }
}

pub(crate) fn build_confirm_urls(primary_url: &str) -> Vec<String> {
    let trimmed = primary_url.trim();
    let is_builtin = BUILTIN_TEST_URLS.iter().any(|&u| u.eq_ignore_ascii_case(trimmed));
    if !is_builtin {
        return vec![trimmed.to_string()];
    }
    let mut urls = Vec::with_capacity(MAX_CONFIRM_URLS);
    urls.push(trimmed.to_string());
    for &candidate in &BUILTIN_TEST_URLS {
        if urls.len() >= MAX_CONFIRM_URLS {
            break;
        }
        if !candidate.eq_ignore_ascii_case(trimmed) {
            urls.push(candidate.to_string());
        }
    }
    urls
}

/// Races up to 3 built-in probe URLs (or only the user's custom URL) to confirm whether
/// a node is genuinely unreachable, avoiding false positives from single-endpoint hiccups.
async fn confirm_node_reachable(
    engine: &KernelEngine,
    runtime_name: &str,
    primary_url: &str,
    timeout_ms: u32,
) -> Option<u32> {
    let urls = build_confirm_urls(primary_url);
    let probe_timeout = Duration::from_millis(u64::from(timeout_ms) + 1500);
    let mut join_set = tokio::task::JoinSet::new();
    for url in urls {
        let eng = engine.clone();
        let name = runtime_name.to_string();
        join_set.spawn(async move {
            tokio::time::timeout(probe_timeout, eng.test_delay(&name, Some(&url), Some(timeout_ms)))
                .await
                .ok()
                .and_then(Result::ok)
                .filter(|&d| d > 0)
        });
    }
    while let Some(res) = join_set.join_next().await {
        if let Ok(Some(delay)) = res {
            join_set.abort_all();
            return Some(delay);
        }
    }
    None
}

fn emit_heal_status(state: &AppState, mapping_id: &str, port: u16, healing: bool) {
    if let Some(handle) = state.app_handle.read().as_ref() {
        let _ = handle.emit(
            "port-auto-heal-status",
            &PortAutoHealStatusEvent {
                mapping_id: mapping_id.to_string(),
                port,
                healing,
            },
        );
    }
}

/// Collects all eligible same-region candidate nodes across enabled subscriptions,
/// excluding the port's currently dead primary/backup, chain exit hop, and any node
/// already bound to another non-residential listener (1:1 binding invariant).
pub fn collect_same_region_candidates(
    mapping: &PortMapping,
    target_region: &str,
    profiles: &[ProfileItem],
    all_nodes: &[ProxyNode],
    all_mappings: &[PortMapping],
) -> Vec<RegionCandidate> {
    if target_region == REGION_OTHER {
        return Vec::new();
    }

    let enabled_profiles: HashMap<&str, &str> = profiles
        .iter()
        .filter(|p| p.enabled)
        .map(|p| (p.id.as_str(), p.name.as_str()))
        .collect();

    let occupied_primary: HashSet<(&str, &str)> = all_mappings
        .iter()
        .filter(|other| other.id != mapping.id && other.residential_proxy_id.is_none())
        .map(|other| (other.profile_id.as_str(), other.node_name.as_str()))
        .collect();

    let fb_pair: Option<(&str, &str)> = mapping
        .fallback_node_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|fb| {
            let pid = mapping.fallback_profile_id.as_deref().unwrap_or(&mapping.profile_id);
            (pid, fb)
        });

    let chain_exit_pair: Option<(&str, &str)> = mapping
        .chain_exit_node_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|exit| {
            let pid = mapping.chain_exit_profile_id.as_deref().unwrap_or(&mapping.profile_id);
            (pid, exit)
        });

    let mut seen_runtime_names = HashSet::new();
    let mut candidates = Vec::new();

    for node in all_nodes {
        let Some(profile_id) = node.profile_id.as_deref() else {
            continue;
        };
        let Some(&profile_name) = enabled_profiles.get(profile_id) else {
            continue;
        };
        if node.name == "DIRECT" || node.name == "REJECT" {
            continue;
        }
        if extract_region_code(&node.name) != target_region {
            continue;
        }
        // Exclude current dead primary and dead backup.
        if profile_id == mapping.profile_id && node.name == mapping.node_name {
            continue;
        }
        if fb_pair == Some((profile_id, node.name.as_str())) {
            continue;
        }
        if chain_exit_pair == Some((profile_id, node.name.as_str())) {
            continue;
        }
        // Respect 1:1 binding invariant.
        if occupied_primary.contains(&(profile_id, node.name.as_str())) {
            continue;
        }

        let runtime_name = node
            .runtime_name
            .clone()
            .unwrap_or_else(|| format!("[{}] {}", profile_name, node.name));
        if !seen_runtime_names.insert(runtime_name.clone()) {
            continue;
        }

        candidates.push(RegionCandidate {
            profile_id: profile_id.to_string(),
            profile_name: profile_name.to_string(),
            node_name: node.name.clone(),
            runtime_name,
        });
    }

    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{InboundProtocol, ProfileType};

    fn make_profile(id: &str, name: &str, enabled: bool) -> ProfileItem {
        ProfileItem {
            id: id.into(),
            name: name.into(),
            profile_type: ProfileType::Remote,
            url: None,
            file_path: String::new(),
            auto_update_interval_mins: 0,
            last_updated_at: 0,
            node_count: 0,
            subscription_info: None,
            user_agent: None,
            enabled,
        }
    }

    fn make_node(profile_id: &str, profile_name: &str, name: &str) -> ProxyNode {
        ProxyNode {
            name: name.into(),
            node_type: "ss".into(),
            server: "1.1.1.1".into(),
            port: 443,
            latency: None,
            profile_id: Some(profile_id.into()),
            profile_name: Some(profile_name.into()),
            runtime_name: Some(format!("[{profile_name}] {name}")),
        }
    }

    #[test]
    fn collects_only_unbound_enabled_same_region_candidates() {
        let profiles = vec![
            make_profile("p1", "SubA", true),
            make_profile("p2", "SubB", false), // disabled
        ];
        let nodes = vec![
            make_node("p1", "SubA", "🇭🇰 香港 01"),      // dead primary
            make_node("p1", "SubA", "🇭🇰 香港 02"),      // dead backup
            make_node("p1", "SubA", "🇭🇰 香港 03"),      // occupied by another port
            make_node("p1", "SubA", "🇭🇰 香港 04 3x"),   // eligible
            make_node("p1", "SubA", "🇭🇰 香港 05 x0.5"), // eligible
            make_node("p1", "SubA", "🇯🇵 日本 01"),      // different region
            make_node("p2", "SubB", "🇭🇰 香港 06"),      // disabled profile
        ];

        let target = PortMapping {
            id: "m1".into(),
            port: 7891,
            protocol: InboundProtocol::Mixed,
            profile_id: "p1".into(),
            node_name: "🇭🇰 香港 01".into(),
            fallback_profile_id: Some("p1".into()),
            fallback_node_name: Some("🇭🇰 香港 02".into()),
            enabled: true,
            auto_heal: true,
            ..PortMapping::default()
        };
        let other = PortMapping {
            id: "m2".into(),
            port: 7892,
            protocol: InboundProtocol::Mixed,
            profile_id: "p1".into(),
            node_name: "🇭🇰 香港 03".into(),
            enabled: true,
            ..PortMapping::default()
        };

        let candidates = collect_same_region_candidates(&target, "HK", &profiles, &nodes, &[target.clone(), other]);
        let names: Vec<&str> = candidates.iter().map(|c| c.node_name.as_str()).collect();
        assert_eq!(names, vec!["🇭🇰 香港 04 3x", "🇭🇰 香港 05 x0.5"]);
    }

    #[test]
    fn resolves_region_from_fallback_when_primary_is_unrecognized() {
        let m = PortMapping {
            node_name: "Private-Node-01".into(),
            fallback_node_name: Some("🇯🇵 Tokyo-02".into()),
            ..PortMapping::default()
        };
        assert_eq!(resolve_target_region(&m), "JP");
    }

    #[test]
    fn eligibility_excludes_direct_and_residential_chain_ports() {
        let normal = PortMapping {
            id: "m1".into(),
            node_name: "HK-01".into(),
            enabled: true,
            auto_heal: true,
            ..PortMapping::default()
        };
        assert!(is_auto_heal_eligible(&normal));

        let direct = PortMapping {
            id: FIXED_DIRECT_PORT_ID.into(),
            node_name: "DIRECT".into(),
            enabled: true,
            auto_heal: true,
            ..PortMapping::default()
        };
        assert!(!is_auto_heal_eligible(&direct));

        let res_chain = PortMapping {
            id: "m2".into(),
            node_name: "HK-01".into(),
            residential_proxy_id: Some("res-1".into()),
            enabled: true,
            auto_heal: true,
            ..PortMapping::default()
        };
        assert!(!is_auto_heal_eligible(&res_chain));
    }

    #[test]
    fn cooldown_blocks_and_clear_resets() {
        let coord = AutoHealCoordinator::new();
        assert!(!coord.is_in_cooldown_or_healing("m1"));
        coord
            .runtime
            .lock()
            .last_heal_attempt
            .insert("m1".into(), Instant::now());
        assert!(coord.is_in_cooldown_or_healing("m1"));
        coord.clear_port_cooldown("m1");
        assert!(!coord.is_in_cooldown_or_healing("m1"));
    }
}
