use crate::client::DEFAULT_START_TIMEOUT_SECS;
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "mm",
    version,
    about = "Mihomo Multi CLI — query, toggle, test, and copy proxy listeners from the terminal"
)]
pub struct Cli {
    /// Output raw JSON for scripting and automation
    #[arg(long, global = true)]
    pub json: bool,

    /// Disable ANSI color output
    #[arg(long, global = true)]
    pub no_color: bool,

    /// Override Mihomo Multi data directory containing ctl.json (also reads MIHOMO_MULTI_DATA_DIR)
    #[arg(long, global = true)]
    pub data_dir: Option<PathBuf>,

    /// Override CLI output language (zh-CN or en-US, also reads MM_LANG)
    #[arg(long, global = true)]
    pub lang: Option<String>,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Start the Mihomo Multi desktop application if it is not already running
    Start {
        /// Launch minimized to the system tray
        #[arg(short = 's', long)]
        silent: bool,
        /// Do not wait for the control server to become ready
        #[arg(long)]
        no_wait: bool,
        /// Maximum seconds to wait for control server readiness
        #[arg(long, default_value_t = DEFAULT_START_TIMEOUT_SECS)]
        timeout: u64,
    },

    /// Stop the running Mihomo Multi desktop application gracefully
    Stop {
        /// Do not wait for the application to finish shutting down
        #[arg(long)]
        no_wait: bool,
        /// Maximum seconds to wait for shutdown completion
        #[arg(long, default_value_t = 10)]
        timeout: u64,
    },

    /// Show or bring the running desktop application window to the foreground
    Show,

    /// Show core, listener, network, system proxy, TUN, and terminal env status
    Status,

    /// Manage the Mihomo core lifecycle without closing the desktop app
    #[command(
        after_help = "Examples:\n  mm core status\n  mm core start\n  mm core stop\n  mm core restart\n  mm core status --json"
    )]
    Core {
        #[command(subcommand)]
        action: CoreAction,
    },

    /// Inspect or re-check host internet connectivity
    #[command(after_help = "Examples:\n  mm net status\n  mm net check\n  mm net check --json")]
    Net {
        #[command(subcommand)]
        action: NetAction,
    },

    /// Show application version, data directory, controller URL, and LAN IP addresses
    #[command(after_help = "Examples:\n  mm info\n  mm info --json")]
    Info,

    /// Relaunch the running desktop app with administrator privileges (UAC)
    #[command(after_help = "Examples:\n  mm restart-admin\n  mm restart-admin --json")]
    RestartAdmin,

    /// Manage global and per-port routing rules (plus shared preset services)
    #[command(
        after_help = "Match types: domain-suffix, domain, domain-regex, domain-keyword, ip-cidr\nTarget types: direct, port (--target-port), node (--target-sub + --target-node)\n\nExamples:\n  mm rule presets --category ai\n  mm rule list --global\n  mm rule add --global --preset openai --target port --target-port 17890\n  mm rule add --port 17890 --name Internal --match ip-cidr --payload 10.0.0.0/8 --target direct\n  mm rule move --global r-123456 --to 0"
    )]
    Rule {
        #[command(subcommand)]
        action: RuleAction,
    },

    /// Manage residential proxy exits and test chain egress
    #[command(
        after_help = "Examples:\n  mm res list\n  mm res show US-Home\n  mm res add --name US-Home --protocol socks5 --server proxy.example.com --port 1080 --username user --password pass\n  mm res test --res US-Home --sub Work --node HK-01\n  mm res test --upstream-sub Work --upstream-node HK-01 --exit-node JP-01"
    )]
    Res {
        #[command(subcommand)]
        action: ResAction,
    },

    /// Manage port listeners (CRUD, failover, auto-heal, swap, drift, history)
    #[command(
        after_help = "Examples:\n  mm port list\n  mm port show 17890\n  mm port next\n  mm port add 17899 --sub MySub --node HK-01 --desc \"Profile A\"\n  mm port auto-heal 17890 on\n  mm port drift"
    )]
    Port {
        #[command(subcommand)]
        action: PortAction,
    },

    /// List all configured port listeners
    #[command(visible_alias = "ls")]
    List,

    /// Enable a port listener and hot-reload Mihomo
    Enable {
        /// Listening port number
        port: u16,
    },

    /// Disable a port listener and hot-reload Mihomo
    Disable {
        /// Listening port number
        port: u16,
    },

    /// Manage subscriptions (list, show, add, edit, enable/disable, rm, update, auto-update)
    #[command(
        after_help = "Examples:\n  mm sub list\n  mm sub show MySub\n  mm sub add-remote --name MySub --url https://example.com/sub.yaml --interval-mins 60\n  mm sub add-local --name Local --file ./nodes.yaml\n  mm sub auto-update status"
    )]
    Sub {
        #[command(subcommand)]
        action: SubAction,
    },

    /// Proxy node queries
    Node {
        #[command(subcommand)]
        action: NodeAction,
    },

    /// Run download throughput speed tests against a node or listener port
    #[command(
        after_help = "Sources: auto, cloudflare, google, microsoft, ovh\nLimits: --max-bytes 1048576..=1073741824 (default 104857600, 0=unlimited), --max-duration-ms 1000..=60000 (default 8000)\n\nExamples:\n  mm speed sources\n  mm speed port 17890 --source cloudflare --max-bytes 1048576 --max-duration-ms 5000\n  mm speed node \"HK 01\" --sub Work --max-duration-ms 5000\n  mm speed cancel"
    )]
    Speed {
        #[command(subcommand)]
        action: SpeedAction,
    },

    /// Latency test for a single node, a subscription, or a listener port
    #[command(args_conflicts_with_subcommands = true)]
    Test {
        /// Node index (from `node list`) or node name for quick latency test
        target: Option<String>,
        /// Custom test URL
        #[arg(long)]
        url: Option<String>,
        /// Timeout in milliseconds
        #[arg(long)]
        timeout: Option<u32>,
        #[command(subcommand)]
        action: Option<TestAction>,
    },

    /// View/edit AppConfig fields (including appearance/skin fields; works offline on config.json)
    #[command(
        after_help = "Examples:\n  mm config list\n  mm config get theme\n  mm config set theme dark\n  mm config set acrylicEffect true\n  mm config set acrylicBlur 16\n  mm config set timeoutMs 5000"
    )]
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },

    /// View or update MRS ruleset databases
    Ruleset {
        #[command(subcommand)]
        action: RulesetAction,
    },

    /// Manage Windows UWP loopback exemptions (Windows only)
    Uwp {
        #[command(subcommand)]
        action: UwpAction,
    },

    /// Manage CLI binary installation, alias, and shell integration
    Cli {
        #[command(subcommand)]
        action: CliManageAction,
    },

    /// View, enable on a port, or disable system proxy; manage bypass list & sync-env
    #[command(args_conflicts_with_subcommands = true)]
    Sysproxy {
        /// Port number or "off"; omit to show current status
        target: Option<String>,
        #[command(subcommand)]
        action: Option<SysproxyAction>,
    },

    /// View, enable on a port, or disable TUN mode
    Tun {
        /// Port number or "off"; omit to show current status
        target: Option<String>,
    },

    /// Bind or clear terminal proxy environment variables (omit port to clear)
    Env(EnvArgs),

    /// Probe the current egress IP of a listener port, direct connection, or proxy node
    #[command(
        args_conflicts_with_subcommands = true,
        after_help = "Examples:\n  mm ip 17890\n  mm ip 17890 -c --timeout 8000\n  mm ip direct\n  mm ip node \"HK 01\" --sub Work"
    )]
    Ip {
        /// Listening port number (backward-compatible shorthand)
        port: Option<u16>,
        /// Copy the probed IP address to clipboard
        #[arg(short = 'c', long)]
        copy: bool,
        /// Probe timeout in milliseconds
        #[arg(long)]
        timeout: Option<u64>,
        #[command(subcommand)]
        action: Option<IpAction>,
    },

    /// Probe IP purity/quality report (CleanIP + IPPure cross-check)
    #[command(
        after_help = "Retry sources: cleanip, ippure\n\nExamples:\n  mm quality port 17890\n  mm quality port 17890 --retry ippure\n  mm quality node \"HK 01\" --sub Work"
    )]
    Quality {
        #[command(subcommand)]
        action: QualityAction,
    },

    /// Inspect and close active Mihomo connections
    #[command(
        after_help = "Examples:\n  mm conn list\n  mm conn list --port 17890 --query github\n  mm conn close <id>\n  mm conn close-all"
    )]
    Conn {
        #[command(subcommand)]
        action: ConnAction,
    },

    /// Read recent sniffed access logs (domains, ports, rules, chains)
    #[command(
        after_help = "Examples:\n  mm sniff logs --limit 20\n  mm sniff logs --port 17890 --since-ms 1730000000000"
    )]
    Sniff {
        #[command(subcommand)]
        action: SniffAction,
    },

    /// Inspect node availability analytics, configure weights, or clear history
    #[command(
        after_help = "Examples:\n  mm analytics show --hours 24\n  mm analytics weights get\n  mm analytics weights set --timeout-count 30 --latency-quality 20\n  mm analytics weights reset\n  mm analytics clear"
    )]
    Analytics {
        #[command(subcommand)]
        action: AnalyticsAction,
    },

    /// Probe streaming and AI service unlock status
    #[command(after_help = "Examples:\n  mm unlock port 17890\n  mm unlock node \"HK 01\" --sub Work --timeout 12000")]
    Unlock {
        #[command(subcommand)]
        action: UnlockAction,
    },

    /// Output or copy quick-copy proxy strings (env, host, http, socks5, curl)
    Copy {
        /// Listening port number
        port: u16,
        /// Format: env, host, http, socks5, curl (omit to list all formats)
        format: Option<String>,
        /// Print only without writing to clipboard
        #[arg(long)]
        print: bool,
        /// Shell syntax when format is env or omitted: pwsh, cmd, sh
        #[arg(long)]
        shell: Option<String>,
    },

    /// Print shell integration snippet so `<alias> env [port]` updates the current terminal
    Init {
        /// Target shell: pwsh, bash, zsh, cmd (auto-detected if omitted)
        shell: Option<String>,
        /// CLI command alias name (defaults to mm)
        #[arg(long, default_value = "mm")]
        alias: String,
    },

    /// Get or set the application & CLI language (zh-CN / en-US)
    Lang {
        /// Target language (zh, en, zh-CN, en-US). Omit to show current language.
        target: Option<String>,
    },

    /// Check for updates, print release notes, and download the latest release
    Update {
        /// Only check for updates without downloading
        #[arg(short = 'c', long)]
        check: bool,
    },

    /// Export the complete CLI command tree schema as JSON (dynamically generated from clap)
    Schema,

    /// Internal NSIS post-install hook (registers CLI alias and user PATH)
    #[command(name = "__nsis-install", hide = true)]
    NsisInstall,

    /// Internal NSIS post-uninstall hook (cleans up release CLI alias and user PATH)
    #[command(name = "__nsis-uninstall", hide = true)]
    NsisUninstall,
}

#[derive(Subcommand, Debug)]
pub enum CoreAction {
    /// Show Mihomo core running state, PID, version, uptime, and controller port
    Status,

    /// Start the Mihomo core (fails with conflict if already running)
    Start,

    /// Stop the Mihomo core without closing the desktop app (fails if not running)
    Stop,

    /// Restart the Mihomo core and re-sync runtime configuration
    Restart,

    /// Check GitHub releases for a newer Mihomo core version
    CheckUpdate,

    /// Download, verify, and apply the latest Mihomo core binary
    Upgrade,
}

#[derive(Subcommand, Debug)]
pub enum ConfigAction {
    /// List all configurable AppConfig fields (secrets redacted by default)
    #[command(visible_alias = "ls")]
    List {
        /// Show real value of sensitive fields such as controllerSecret
        #[arg(long)]
        reveal_secret: bool,
    },
    /// Get a single AppConfig field value
    Get {
        /// Config field key (camelCase or snake_case, e.g. theme, acrylicBlur, timeoutMs)
        key: String,
        /// Show real value of sensitive fields such as controllerSecret
        #[arg(long)]
        reveal_secret: bool,
    },
    /// Update a single AppConfig field with validation (emits app:config-changed online)
    Set {
        /// Config field key (camelCase or snake_case)
        key: String,
        /// New value (use "none" to clear optional fields)
        value: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum SysproxyAction {
    /// Manage user-defined system proxy bypass entries
    Bypass {
        #[command(subcommand)]
        action: SysproxyBypassAction,
    },
    /// Toggle syncing system proxy settings to user environment variables (on/off)
    SyncEnv {
        /// Desired state: on or off
        state: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum SysproxyBypassAction {
    /// List user-defined bypass entries
    #[command(visible_alias = "ls")]
    List,
    /// Show built-in default bypass entries
    Defaults,
    /// Add a user-defined bypass entry
    Add {
        /// Domain, wildcard, IP, or CIDR
        item: String,
    },
    /// Remove a user-defined bypass entry
    #[command(visible_alias = "delete")]
    Rm {
        /// Entry to remove
        item: String,
    },
    /// Clear all user-defined bypass entries
    Clear,
}

#[derive(Subcommand, Debug)]
pub enum RulesetAction {
    /// Show MRS ruleset file status and sizes
    Info,
    /// Download updated MRS rulesets and reload running core
    Update,
}

#[derive(Subcommand, Debug)]
pub enum UwpAction {
    /// Show UWP loopback exemption summary stats
    Status,
    /// List UWP apps with exemption status
    #[command(visible_alias = "ls")]
    List {
        /// Filter: all, exempted, or unexempted
        #[arg(long, default_value = "all")]
        filter: String,
        /// Filter by display name, package family name, or SID
        #[arg(long, short = 'q')]
        query: Option<String>,
    },
    /// Refresh and clean up stale UWP loopback exemptions
    Refresh,
    /// Exempt all UWP apps and enable auto-exempt
    ExemptAll,
    /// Clear all UWP loopback exemptions and disable auto-exempt
    ClearAll,
}

#[derive(Subcommand, Debug)]
pub enum CliManageAction {
    /// Show CLI installation, alias, PATH, and shell integration status
    Status,
    /// Update CLI command alias
    Alias {
        /// New CLI command alias (e.g. mm)
        name: String,
    },
    /// Install CLI binary and add to user PATH
    Install,
    /// Uninstall CLI alias from user PATH
    Uninstall,
    /// Install shell integration snippet
    ShellInstall,
}

#[derive(Subcommand, Debug)]
pub enum NetAction {
    /// Show cached host network connectivity status
    Status,

    /// Actively re-probe host network connectivity now
    Check,
}

#[derive(Subcommand, Debug)]
pub enum PortAction {
    /// List all configured port listeners with primary, fallback, delay, and flags
    #[command(visible_alias = "ls")]
    List,

    /// Show detailed configuration and drift status for a single port listener
    Show {
        /// Listening port number
        port: u16,
    },

    /// Add a new port listener bound 1:1 to a proxy node
    #[command(
        after_help = "Examples:\n  mm port add 17899 --sub Work --node HK-01\n  mm port add 17899 --sub Work --node HK-01 --fallback-node JP-01 --auto-heal"
    )]
    Add {
        /// Listening port number (1-65535)
        port: u16,
        /// Inbound protocol: mixed, http, socks5
        #[arg(long, default_value = "mixed")]
        protocol: String,
        /// Primary subscription name or ID
        #[arg(long)]
        sub: String,
        /// Primary proxy node name
        #[arg(long)]
        node: String,
        /// Optional fallback subscription name or ID (defaults to --sub)
        #[arg(long)]
        fallback_sub: Option<String>,
        /// Optional fallback proxy node name
        #[arg(long)]
        fallback_node: Option<String>,
        /// Optional description / label
        #[arg(long)]
        desc: Option<String>,
        /// Create listener in disabled state
        #[arg(long)]
        disabled: bool,
        /// Disable CN bypass rules on this listener
        #[arg(long)]
        no_bypass_cn: bool,
        /// Enable auto-heal node recovery
        #[arg(long)]
        auto_heal: bool,
        /// Lock traffic to fallback node manually
        #[arg(long)]
        manual_fallback: bool,
        /// Chain exit residential proxy ID or name (use "none" for no chain)
        #[arg(long, conflicts_with_all = ["chain_exit_sub", "chain_exit_node"])]
        residential: Option<String>,
        /// Chain exit node subscription name or ID (defaults to --sub)
        #[arg(long, conflicts_with = "residential")]
        chain_exit_sub: Option<String>,
        /// Chain exit proxy node name (dual-hop node chain)
        #[arg(long, conflicts_with = "residential")]
        chain_exit_node: Option<String>,
    },

    /// Edit an existing port listener (supports editing fixed-direct port/protocol/desc)
    #[command(
        after_help = "Examples:\n  mm port edit 17899 --desc \"Updated\"\n  mm port edit 17899 --new-port 17900 --protocol http\n  mm port edit 17899 --clear-fallback"
    )]
    Edit {
        /// Current listening port number
        port: u16,
        /// Change listening port number
        #[arg(long)]
        new_port: Option<u16>,
        /// Inbound protocol: mixed, http, socks5
        #[arg(long)]
        protocol: Option<String>,
        /// New primary subscription name or ID
        #[arg(long)]
        sub: Option<String>,
        /// New primary proxy node name
        #[arg(long)]
        node: Option<String>,
        /// New fallback subscription name or ID
        #[arg(long)]
        fallback_sub: Option<String>,
        /// New fallback proxy node name
        #[arg(long)]
        fallback_node: Option<String>,
        /// Remove fallback node configuration
        #[arg(long, conflicts_with_all = ["fallback_sub", "fallback_node"])]
        clear_fallback: bool,
        /// New description / label
        #[arg(long, conflicts_with = "clear_desc")]
        desc: Option<String>,
        /// Clear description / label
        #[arg(long, conflicts_with = "desc")]
        clear_desc: bool,
        /// Enable listener
        #[arg(long, conflicts_with = "disable")]
        enable: bool,
        /// Disable listener
        #[arg(long, conflicts_with = "enable")]
        disable: bool,
        /// Set CN bypass (true/false)
        #[arg(long)]
        bypass_cn: Option<bool>,
        /// Set auto-heal (true/false)
        #[arg(long)]
        auto_heal: Option<bool>,
        /// Set manual fallback lock (true/false)
        #[arg(long)]
        manual_fallback: Option<bool>,
        /// Chain exit residential proxy ID or name (use "none" to clear)
        #[arg(long, conflicts_with_all = ["chain_exit_sub", "chain_exit_node", "clear_chain_exit"])]
        residential: Option<String>,
        /// Chain exit node subscription name or ID
        #[arg(long, conflicts_with_all = ["residential", "clear_chain_exit"])]
        chain_exit_sub: Option<String>,
        /// Chain exit proxy node name (dual-hop node chain)
        #[arg(long, conflicts_with_all = ["residential", "clear_chain_exit"])]
        chain_exit_node: Option<String>,
        /// Remove any configured residential or node chain exit
        #[arg(long, conflicts_with_all = ["residential", "chain_exit_sub", "chain_exit_node"])]
        clear_chain_exit: bool,
    },

    /// Delete a port listener (cannot delete fixed-direct listener)
    #[command(visible_alias = "delete")]
    Rm {
        /// Listening port number
        port: u16,
    },

    /// Enable a port listener and hot-reload
    Enable {
        /// Listening port number
        port: u16,
    },

    /// Disable a port listener and hot-reload
    Disable {
        /// Listening port number
        port: u16,
    },

    /// Switch failover mode between auto and manual lock
    Fallback {
        /// Listening port number
        port: u16,
        /// Failover mode: auto or manual
        mode: String,
    },

    /// Toggle auto-heal node recovery (on/off)
    AutoHeal {
        /// Listening port number
        port: u16,
        /// Switch value: on or off
        state: String,
    },

    /// Swap primary and fallback nodes on a port listener
    SwapFallback {
        /// Listening port number
        port: u16,
    },

    /// Swap listener port numbers between two mappings
    Swap {
        /// First listening port number
        port_a: u16,
        /// Second listening port number
        port_b: u16,
    },

    /// Check whether a local port is available for binding
    Check {
        /// Port number to probe
        port: u16,
    },

    /// Suggest the next available listening port
    Next {
        /// Optional starting port number
        #[arg(long)]
        from: Option<u16>,
    },

    /// List ports currently flagged as occupied
    Occupied,

    /// Show configuration drift reports across all port listeners
    Drift,

    /// Show live primary/fallback routing status for failover-configured ports
    FallbackStatus,

    /// View or clear process usage history for a port (pass "clear" to wipe)
    History {
        /// Listening port number
        port: u16,
        /// Optional action: "clear" to remove recorded process history
        action: Option<String>,
    },
}

#[derive(clap::Args, Debug, Clone)]
#[group(required = true, multiple = false)]
pub struct RuleScopeArgs {
    /// Target global routing rules
    #[arg(long)]
    pub global: bool,
    /// Target rules on a specific port listener
    #[arg(long)]
    pub port: Option<u16>,
}

#[derive(Subcommand, Debug)]
pub enum RuleAction {
    /// List built-in preset services (shared with the desktop UI)
    Presets {
        /// Optional category filter: ai, social, dev, media, game, general
        #[arg(long)]
        category: Option<String>,
        /// Optional keyword filter (matches id, name, description, or domains)
        #[arg(long, short = 'q')]
        query: Option<String>,
    },

    /// List global or per-port routing rules in priority order
    #[command(visible_alias = "ls")]
    List {
        #[command(flatten)]
        scope: RuleScopeArgs,
    },

    /// Add a routing rule from a preset service or custom match payloads
    #[command(
        after_help = "Match types: domain-suffix, domain, domain-regex, domain-keyword, ip-cidr\nTarget types: direct, port (--target-port), node (--target-sub + --target-node)\n\nExamples:\n  mm rule add --global --preset openai --target port --target-port 17890\n  mm rule add --port 17890 --name MySite --match domain-suffix --payload example.com --payload example.org --target direct"
    )]
    Add {
        #[command(flatten)]
        scope: RuleScopeArgs,
        /// Preset service ID (run `mm rule presets` to list IDs)
        #[arg(long, conflicts_with_all = ["match_type", "payload"])]
        preset: Option<String>,
        /// Rule display name (defaults to first payload for custom rules)
        #[arg(long)]
        name: Option<String>,
        /// Match type: domain-suffix, domain, domain-regex, domain-keyword, ip-cidr
        #[arg(long = "match")]
        match_type: Option<String>,
        /// Match payload (repeatable for multiple domains/CIDRs)
        #[arg(long)]
        payload: Vec<String>,
        /// Target type: direct, port, or node
        #[arg(long)]
        target: String,
        /// Target subscription name or ID (required when --target node)
        #[arg(long)]
        target_sub: Option<String>,
        /// Target proxy node name (required when --target node)
        #[arg(long)]
        target_node: Option<String>,
        /// Target listener port number (required when --target port)
        #[arg(long)]
        target_port: Option<u16>,
        /// Create rule in disabled state
        #[arg(long)]
        disabled: bool,
    },

    /// Edit an existing routing rule
    Edit {
        #[command(flatten)]
        scope: RuleScopeArgs,
        /// Rule ID or unique prefix (>=6 chars)
        id: String,
        /// New display name
        #[arg(long)]
        name: Option<String>,
        /// New match type: domain-suffix, domain, domain-regex, domain-keyword, ip-cidr
        #[arg(long = "match")]
        match_type: Option<String>,
        /// Replace payloads (repeatable)
        #[arg(long)]
        payload: Vec<String>,
        /// New target type: direct, port, or node
        #[arg(long)]
        target: Option<String>,
        /// New target subscription name or ID
        #[arg(long)]
        target_sub: Option<String>,
        /// New target proxy node name
        #[arg(long)]
        target_node: Option<String>,
        /// New target listener port number
        #[arg(long)]
        target_port: Option<u16>,
        /// Enable rule
        #[arg(long, conflicts_with = "disable")]
        enable: bool,
        /// Disable rule
        #[arg(long, conflicts_with = "enable")]
        disable: bool,
    },

    /// Delete a routing rule
    #[command(visible_alias = "delete")]
    Rm {
        #[command(flatten)]
        scope: RuleScopeArgs,
        /// Rule ID or unique prefix (>=6 chars)
        id: String,
    },

    /// Enable a routing rule
    Enable {
        #[command(flatten)]
        scope: RuleScopeArgs,
        /// Rule ID or unique prefix (>=6 chars)
        id: String,
    },

    /// Disable a routing rule
    Disable {
        #[command(flatten)]
        scope: RuleScopeArgs,
        /// Rule ID or unique prefix (>=6 chars)
        id: String,
    },

    /// Reorder a routing rule to a 0-based priority index
    Move {
        #[command(flatten)]
        scope: RuleScopeArgs,
        /// Rule ID or unique prefix (>=6 chars)
        id: String,
        /// Destination 0-based index (0 = highest priority)
        #[arg(long)]
        to: usize,
    },

    /// Test connectivity/latency for a routing rule's target exit
    Test {
        #[command(flatten)]
        scope: RuleScopeArgs,
        /// Rule ID or unique prefix (>=6 chars)
        id: String,
        /// Optional test URL (for node targets)
        #[arg(long)]
        url: Option<String>,
        /// Optional timeout in milliseconds
        #[arg(long)]
        timeout: Option<u32>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ResAction {
    /// List all saved residential proxy exits (passwords redacted)
    #[command(visible_alias = "ls")]
    List,

    /// Show details for a single residential proxy exit (password redacted)
    Show {
        /// Residential proxy ID, prefix (>=6 chars), or name
        target: String,
    },

    /// Add a new residential proxy exit
    Add {
        /// Optional custom ID (UUID generated when omitted)
        #[arg(long)]
        id: Option<String>,
        /// Display name
        #[arg(long)]
        name: String,
        /// Protocol: http or socks5
        #[arg(long)]
        protocol: String,
        /// Hostname or IP (without scheme or port)
        #[arg(long)]
        server: String,
        /// Port number (1-65535)
        #[arg(long)]
        port: u16,
        /// Optional auth username (must be paired with --password)
        #[arg(long)]
        username: Option<String>,
        /// Optional auth password (must be paired with --username)
        #[arg(long)]
        password: Option<String>,
    },

    /// Edit an existing residential proxy exit (omitting --password keeps existing password)
    Edit {
        /// Residential proxy ID, prefix (>=6 chars), or name
        target: String,
        /// New display name
        #[arg(long)]
        name: Option<String>,
        /// New protocol: http or socks5
        #[arg(long)]
        protocol: Option<String>,
        /// New hostname or IP
        #[arg(long)]
        server: Option<String>,
        /// New port number (1-65535)
        #[arg(long)]
        port: Option<u16>,
        /// New auth username
        #[arg(long, conflicts_with = "clear_auth")]
        username: Option<String>,
        /// New auth password
        #[arg(long, conflicts_with = "clear_auth")]
        password: Option<String>,
        /// Clear both username and password
        #[arg(long, conflicts_with_all = ["username", "password"])]
        clear_auth: bool,
    },

    /// Delete a residential proxy exit (rejected if referenced by any port)
    #[command(visible_alias = "delete")]
    Rm {
        /// Residential proxy ID, prefix (>=6 chars), or name
        target: String,
    },

    /// Test a residential chain (--res + --sub + --node) or dual-hop node chain (--upstream-sub + --upstream-node + --exit-node)
    #[command(
        after_help = "Examples:\n  mm res test --res US-Home --sub Work --node HK-01\n  mm res test --upstream-sub Work --upstream-node HK-01 --exit-node JP-01"
    )]
    Test {
        /// Residential proxy ID or name (residential chain mode)
        #[arg(long)]
        res: Option<String>,
        /// Upstream subscription name or ID (residential chain mode)
        #[arg(long)]
        sub: Option<String>,
        /// Upstream node name (residential chain mode)
        #[arg(long)]
        node: Option<String>,
        /// Upstream subscription name or ID (dual-hop node chain mode)
        #[arg(long)]
        upstream_sub: Option<String>,
        /// Upstream entry node name (dual-hop node chain mode)
        #[arg(long)]
        upstream_node: Option<String>,
        /// Exit subscription name or ID (defaults to --upstream-sub)
        #[arg(long)]
        exit_sub: Option<String>,
        /// Exit node name (dual-hop node chain mode)
        #[arg(long)]
        exit_node: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum SubAction {
    /// List all subscriptions with ID, type, interval, UA, traffic, and expiry
    #[command(visible_alias = "ls")]
    List,

    /// Show detailed info and node summary for a single subscription
    #[command(after_help = "Examples:\n  mm sub show MySub\n  mm sub show MySub --json")]
    Show {
        /// Subscription ID, ID prefix (>=6 chars), or name
        target: String,
    },

    /// Add a remote HTTP/HTTPS subscription and hot-reload
    #[command(
        after_help = "Examples:\n  mm sub add-remote --name Work --url https://example.com/sub.yaml\n  mm sub add-remote --name Work --url https://example.com/sub.yaml --interval-mins 60 --user-agent clash.meta"
    )]
    AddRemote {
        /// Display name for the subscription
        #[arg(long)]
        name: String,
        /// Remote subscription URL (http:// or https://)
        #[arg(long)]
        url: String,
        /// Auto-update interval in minutes (0 disables auto-update)
        #[arg(long, default_value_t = 0)]
        interval_mins: u32,
        /// Optional custom User-Agent override
        #[arg(long)]
        user_agent: Option<String>,
    },

    /// Add a local YAML subscription file and hot-reload
    #[command(after_help = "Examples:\n  mm sub add-local --name Local --file ./my-nodes.yaml")]
    AddLocal {
        /// Display name for the subscription
        #[arg(long)]
        name: String,
        /// Path to the local Mihomo/Clash YAML file
        #[arg(long)]
        file: PathBuf,
    },

    /// Edit subscription name, URL, auto-update interval, or User-Agent override
    #[command(
        after_help = "Examples:\n  mm sub edit MySub --name NewName\n  mm sub edit MySub --interval-mins 120 --clear-user-agent"
    )]
    Edit {
        /// Subscription ID, ID prefix (>=6 chars), or name
        target: String,
        /// New display name
        #[arg(long)]
        name: Option<String>,
        /// New remote URL (remote subscriptions only)
        #[arg(long)]
        url: Option<String>,
        /// New auto-update interval in minutes (0 disables auto-update)
        #[arg(long)]
        interval_mins: Option<u32>,
        /// New custom User-Agent override (remote subscriptions only)
        #[arg(long, conflicts_with = "clear_user_agent")]
        user_agent: Option<String>,
        /// Clear custom User-Agent override and revert to global default
        #[arg(long, conflicts_with = "user_agent")]
        clear_user_agent: bool,
    },

    /// Enable a subscription and hot-reload
    Enable {
        /// Subscription ID, ID prefix (>=6 chars), or name
        target: String,
    },

    /// Disable a subscription and hot-reload
    Disable {
        /// Subscription ID, ID prefix (>=6 chars), or name
        target: String,
    },

    /// Delete a subscription and hot-reload
    #[command(visible_alias = "delete")]
    Rm {
        /// Subscription ID, ID prefix (>=6 chars), or name
        target: String,
    },

    /// Inspect or trigger the background subscription auto-updater
    #[command(after_help = "Examples:\n  mm sub auto-update status\n  mm sub auto-update check")]
    AutoUpdate {
        #[command(subcommand)]
        action: AutoUpdateAction,
    },

    /// Refresh a specific subscription or all enabled subscriptions
    Update {
        /// Subscription name or ID (omit or pass --all to refresh all enabled)
        target: Option<String>,
        /// Refresh all enabled remote subscriptions
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum AutoUpdateAction {
    /// Show background auto-updater running state and eligible profile count
    Status,

    /// Trigger an immediate eligibility check and update due subscriptions
    Check,
}

#[derive(Subcommand, Debug)]
pub enum NodeAction {
    /// List all nodes, optionally filtered by subscription and node keyword
    #[command(visible_alias = "ls")]
    List {
        /// Optional subscription name or ID filter (supports fuzzy/subsequence match)
        sub: Option<String>,
        /// Optional node name/region filter (supports fuzzy/subsequence match)
        query: Option<String>,
        /// Show only available nodes with valid latency
        #[arg(short = 'a', long)]
        available: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum TestAction {
    /// Test latency of a single node
    Node {
        /// Node name
        name: String,
        /// Custom test URL
        #[arg(long)]
        url: Option<String>,
        /// Timeout in milliseconds
        #[arg(long)]
        timeout: Option<u32>,
    },

    /// Batch-test latency of all nodes in a subscription (or all subscriptions)
    Sub {
        /// Subscription name or ID (omit or pass --all for all nodes)
        target: Option<String>,
        /// Test all nodes across all subscriptions
        #[arg(long)]
        all: bool,
        /// Custom test URL
        #[arg(long)]
        url: Option<String>,
        /// Timeout in milliseconds
        #[arg(long)]
        timeout: Option<u32>,
    },

    /// Test latency of a listener port (primary and/or backup)
    Port {
        /// Listening port number
        port: u16,
        /// Test primary node only
        #[arg(long, conflicts_with = "backup")]
        primary: bool,
        /// Test backup (fallback) node only
        #[arg(long, conflicts_with = "primary")]
        backup: bool,
        /// Custom test URL
        #[arg(long)]
        url: Option<String>,
        /// Timeout in milliseconds
        #[arg(long)]
        timeout: Option<u32>,
    },

    /// Batch-test latency of all enabled port listeners
    Ports {
        /// Custom test URL
        #[arg(long)]
        url: Option<String>,
        /// Timeout in milliseconds
        #[arg(long)]
        timeout: Option<u32>,
        /// Max concurrent probes
        #[arg(long)]
        concurrency: Option<usize>,
    },

    /// Inspect or clear cached node latencies (pass "clear" to wipe cache)
    Cache {
        /// Optional action: pass "clear" to wipe cached latencies
        action: Option<String>,
        /// Optional node name keyword filter
        #[arg(long, short = 'q')]
        query: Option<String>,
        /// Availability filter: all, ok, or timeout
        #[arg(long, default_value = "all")]
        status: String,
    },

    /// Cancel an active batch latency test
    Cancel,
}

#[derive(Subcommand, Debug)]
pub enum SpeedAction {
    /// List built-in download speed test sources and limits
    Sources,

    /// Measure download speed through a proxy node
    Node {
        /// Node name (or DIRECT)
        name: String,
        /// Optional subscription name or ID to disambiguate duplicate names
        #[arg(long)]
        sub: Option<String>,
        /// Speed test source: auto, cloudflare, google, microsoft, ovh (default: auto)
        #[arg(long)]
        source: Option<String>,
        /// Max download bytes: 1048576..=1073741824 (default: 104857600 = 100 MiB, 0 = unlimited)
        #[arg(long)]
        max_bytes: Option<u64>,
        /// Max test duration in ms: 1000..=60000 (default: 8000)
        #[arg(long)]
        max_duration_ms: Option<u64>,
    },

    /// Measure download speed through an enabled port listener
    Port {
        /// Listening port number
        port: u16,
        /// Speed test source: auto, cloudflare, google, microsoft, ovh (default: auto)
        #[arg(long)]
        source: Option<String>,
        /// Max download bytes: 1048576..=1073741824 (default: 104857600 = 100 MiB, 0 = unlimited)
        #[arg(long)]
        max_bytes: Option<u64>,
        /// Max test duration in ms: 1000..=60000 (default: 8000)
        #[arg(long)]
        max_duration_ms: Option<u64>,
    },

    /// Cancel an active download speed test
    Cancel,
}

#[derive(Subcommand, Debug)]
pub enum IpAction {
    /// Probe direct (non-proxied) egress IP
    Direct {
        /// Copy the probed IP address to clipboard
        #[arg(short = 'c', long)]
        copy: bool,
        /// Probe timeout in milliseconds
        #[arg(long)]
        timeout: Option<u64>,
    },
    /// Probe egress IP through a specific proxy node
    Node {
        /// Node name (or DIRECT)
        name: String,
        /// Optional subscription name or ID to disambiguate duplicate names
        #[arg(long)]
        sub: Option<String>,
        /// Copy the probed IP address to clipboard
        #[arg(short = 'c', long)]
        copy: bool,
        /// Probe timeout in milliseconds
        #[arg(long)]
        timeout: Option<u64>,
    },
    /// Probe egress IP through an enabled listening port
    Port {
        /// Listening port number
        port: u16,
        /// Copy the probed IP address to clipboard
        #[arg(short = 'c', long)]
        copy: bool,
        /// Probe timeout in milliseconds
        #[arg(long)]
        timeout: Option<u64>,
    },
}

#[derive(Subcommand, Debug)]
pub enum QualityAction {
    /// Probe IP quality through an enabled listening port
    Port {
        /// Listening port number
        port: u16,
        /// Retry a single source using the cached/previous report: cleanip or ippure
        #[arg(long)]
        retry: Option<String>,
        /// Probe timeout in milliseconds
        #[arg(long)]
        timeout: Option<u64>,
    },
    /// Probe IP quality through a specific proxy node
    Node {
        /// Node name (or DIRECT)
        name: String,
        /// Optional subscription name or ID to disambiguate duplicate names
        #[arg(long)]
        sub: Option<String>,
        /// Retry a single source using the cached/previous report: cleanip or ippure
        #[arg(long)]
        retry: Option<String>,
        /// Probe timeout in milliseconds
        #[arg(long)]
        timeout: Option<u64>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ConnAction {
    /// List active connections (filterable by inbound port or keyword)
    #[command(visible_alias = "ls")]
    List {
        /// Filter by inbound listener port
        #[arg(long)]
        port: Option<u16>,
        /// Filter by host, IP, process, rule, chain, or ID keyword
        #[arg(long, short = 'q')]
        query: Option<String>,
    },
    /// Close a specific connection by ID
    Close {
        /// Connection ID from `mm conn list`
        id: String,
    },
    /// Close all active connections
    CloseAll,
}

#[derive(Subcommand, Debug)]
pub enum SniffAction {
    /// Read recent sniffed domain access log entries
    Logs {
        /// Only return entries at or after this epoch timestamp in milliseconds
        #[arg(long)]
        since_ms: Option<u64>,
        /// Filter by inbound listener port
        #[arg(long)]
        port: Option<u16>,
        /// Maximum number of entries to return (default: 100)
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
}

#[derive(Subcommand, Debug)]
pub enum AnalyticsAction {
    /// Show node availability dashboard summary and rankings
    Show {
        /// Time window in hours (default: 24)
        #[arg(long, default_value_t = 24)]
        hours: u64,
    },
    /// View, update, or reset the 7 scoring weights (each 0..=100)
    Weights {
        #[command(subcommand)]
        action: AnalyticsWeightsAction,
    },
    /// Clear all stored node analytics history
    Clear,
}

#[derive(Subcommand, Debug)]
pub enum AnalyticsWeightsAction {
    /// Show current scoring weights
    Get,
    /// Update one or more scoring weights (0..=100; at least one total > 0)
    Set {
        /// Weight for timeout count penalty (default: 20)
        #[arg(long)]
        timeout_count: Option<f64>,
        /// Weight for timeout duration penalty (default: 15)
        #[arg(long)]
        timeout_duration: Option<f64>,
        /// Weight for connection error rate penalty (default: 20)
        #[arg(long)]
        connection_errors: Option<f64>,
        /// Weight for active average throughput (default: 15)
        #[arg(long)]
        avg_speed: Option<f64>,
        /// Weight for peak throughput (default: 10)
        #[arg(long)]
        max_speed: Option<f64>,
        /// Weight for minimum active throughput (default: 5)
        #[arg(long)]
        min_speed: Option<f64>,
        /// Weight for latency and jitter quality (default: 15)
        #[arg(long)]
        latency_quality: Option<f64>,
    },
    /// Reset all scoring weights to defaults
    Reset,
}

#[derive(Subcommand, Debug)]
pub enum UnlockAction {
    /// Probe streaming and AI service unlock status through an enabled listening port
    Port {
        /// Listening port number
        port: u16,
        /// Probe timeout in milliseconds
        #[arg(long)]
        timeout: Option<u64>,
    },
    /// Probe streaming and AI service unlock status through a specific proxy node
    Node {
        /// Node name (or DIRECT)
        name: String,
        /// Optional subscription name or ID to disambiguate duplicate names
        #[arg(long)]
        sub: Option<String>,
        /// Probe timeout in milliseconds
        #[arg(long)]
        timeout: Option<u64>,
    },
}

#[derive(Args, Debug)]
pub struct EnvArgs {
    /// Port number to bind; omit to clear terminal proxy environment
    pub port: Option<u16>,
    /// Target shell syntax: pwsh, cmd, sh
    #[arg(long)]
    pub shell: Option<String>,
    /// Only update the current shell session without changing global/persisted env proxy
    #[arg(short = 'c', long)]
    pub current: bool,
    /// Emit only the raw shell command on stdout (used by shell wrappers / .cmd shim)
    #[arg(long)]
    pub eval: bool,
}
