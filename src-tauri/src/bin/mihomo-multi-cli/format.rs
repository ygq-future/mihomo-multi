use crate::help::Lang;
use serde_json::Value;
use std::io::IsTerminal;

pub fn print_json(value: &Value) {
    if let Ok(pretty) = serde_json::to_string_pretty(value) {
        println!("{pretty}");
    }
}

#[cfg(windows)]
pub fn enable_windows_ansi() {
    use windows_sys::Win32::System::Console::{
        ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        SetConsoleMode,
    };
    for handle_id in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: Best-effort console mode update on standard handles; failures are ignored.
        unsafe {
            let handle = GetStdHandle(handle_id);
            if handle.is_null() || handle == (-1isize as _) {
                continue;
            }
            let mut mode: u32 = 0;
            if GetConsoleMode(handle, &mut mode) != 0 && (mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING) == 0 {
                let _ = SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
        }
    }
}

#[cfg(not(windows))]
pub fn enable_windows_ansi() {}

#[derive(Clone, Copy)]
pub struct Palette {
    pub enabled: bool,
}

impl Palette {
    pub fn new(no_color: bool) -> Self {
        let env_disabled = std::env::var_os("NO_COLOR").is_some();
        Self {
            enabled: !no_color && !env_disabled && std::io::stdout().is_terminal(),
        }
    }

    pub fn for_stderr(no_color: bool) -> Self {
        let env_disabled = std::env::var_os("NO_COLOR").is_some();
        Self {
            enabled: !no_color && !env_disabled && std::io::stderr().is_terminal(),
        }
    }

    #[cfg(test)]
    pub fn with_enabled(enabled: bool) -> Self {
        Self { enabled }
    }

    fn paint(&self, code: &str, text: &str) -> String {
        if self.enabled {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    pub fn bold(&self, text: &str) -> String {
        self.paint("1", text)
    }
    pub fn bold_cyan(&self, text: &str) -> String {
        self.paint("1;36", text)
    }
    pub fn bold_green(&self, text: &str) -> String {
        self.paint("1;32", text)
    }
    pub fn bold_yellow(&self, text: &str) -> String {
        self.paint("1;33", text)
    }
    pub fn bold_red(&self, text: &str) -> String {
        self.paint("1;31", text)
    }
    pub fn cyan(&self, text: &str) -> String {
        self.paint("36", text)
    }
    pub fn green(&self, text: &str) -> String {
        self.paint("32", text)
    }
    pub fn yellow(&self, text: &str) -> String {
        self.paint("33", text)
    }
    pub fn red(&self, text: &str) -> String {
        self.paint("31", text)
    }
    pub fn magenta(&self, text: &str) -> String {
        self.paint("35", text)
    }
    pub fn blue(&self, text: &str) -> String {
        self.paint("34", text)
    }
    pub fn dim(&self, text: &str) -> String {
        self.paint("2", text)
    }

    pub fn state_badge(&self, on: bool) -> String {
        if on {
            self.bold_green("● ON")
        } else {
            self.dim("○ OFF")
        }
    }

    pub fn delay_badge(&self, delay: Option<u64>, timeout_label: &str) -> String {
        match delay {
            Some(ms) if ms < 150 => self.green(&format!("{ms}ms")),
            Some(ms) if ms <= 400 => self.yellow(&format!("{ms}ms")),
            Some(ms) => self.red(&format!("{ms}ms")),
            None => self.dim(timeout_label),
        }
    }

    pub fn mode_status(&self, val: &Value) -> String {
        if val["enabled"].as_bool().unwrap_or(false) {
            match val["port"].as_u64() {
                Some(p) => format!("{} {}", self.bold_green("● ON"), self.cyan(&format!("(port {p})"))),
                None => self.bold_green("● ON"),
            }
        } else {
            self.dim("○ OFF")
        }
    }
}

/// Strips Regional Indicator flag code points (which Windows monospace terminals render as broken
/// overlapping half-letters) and trims leading whitespace for clean alignment.
pub fn clean_node_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&ch| !('\u{1F1E6}'..='\u{1F1FF}').contains(&ch) && ch != '\u{FE0F}')
        .collect();
    cleaned.trim().to_string()
}

fn char_display_width(ch: char) -> usize {
    let cp = ch as u32;
    if cp == 0 || (0x0300..=0x036F).contains(&cp) || cp == 0x200D || cp == 0xFE0F {
        return 0;
    }
    let is_wide = matches!(
        cp,
        0x1100..=0x115F
            | 0x2329..=0x232A
            | 0x2E80..=0x303E
            | 0x3040..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1F64F
            | 0x1F680..=0x1F6FF
            | 0x1F900..=0x1F9FF
            | 0x20000..=0x2FFFD
            | 0x30000..=0x3FFFD
    );
    if is_wide { 2 } else { 1 }
}

/// Computes visible terminal column width ignoring ANSI CSI escape sequences and counting CJK/wide chars as 2.
pub fn display_width(s: &str) -> usize {
    let mut width = 0usize;
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            let _ = chars.next();
            for esc in chars.by_ref() {
                if ('@'..='~').contains(&esc) {
                    break;
                }
            }
            continue;
        }
        width += char_display_width(ch);
    }
    width
}

pub fn print_table(headers: &[&str], rows: &[Vec<String>], palette: Palette) {
    let mut widths: Vec<usize> = headers.iter().map(|h| display_width(h)).collect();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i < widths.len() {
                widths[i] = widths[i].max(display_width(cell));
            }
        }
    }

    let format_row = |cols: &[String]| -> String {
        cols.iter()
            .enumerate()
            .map(|(i, c)| {
                let w = display_width(c);
                let pad = widths.get(i).copied().unwrap_or(0).saturating_sub(w);
                format!("{c}{}", " ".repeat(pad))
            })
            .collect::<Vec<_>>()
            .join("  ")
    };

    let header_cells: Vec<String> = headers.iter().map(|h| palette.bold_cyan(h)).collect();
    println!("{}", format_row(&header_cells));
    let sep_cells: Vec<String> = widths.iter().map(|w| palette.dim(&"─".repeat(*w))).collect();
    println!("{}", format_row(&sep_cells));
    for row in rows {
        println!("{}", format_row(row));
    }
}

pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| format!("failed to access clipboard: {e}"))?;
    clipboard
        .set_text(text.to_string())
        .map_err(|e| format!("failed to write clipboard: {e}"))
}

fn normalize_timestamp_secs(raw: u64) -> Option<i64> {
    let secs = if raw > 10_000_000_000 { raw / 1000 } else { raw };
    i64::try_from(secs).ok()
}

pub fn format_traffic_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut idx = 0usize;
    while value >= 1024.0 && idx < UNITS.len() - 1 {
        value /= 1024.0;
        idx += 1;
    }
    let formatted = if value >= 100.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    };
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    format!("{trimmed} {}", UNITS[idx])
}

pub fn format_remaining_traffic(info: Option<&Value>, palette: Palette) -> String {
    let Some(info) = info.filter(|v| v.is_object()) else {
        return palette.dim("-");
    };

    let upload = info.get("upload").and_then(Value::as_u64);
    let download = info.get("download").and_then(Value::as_u64);
    let has_used = upload.is_some() || download.is_some();
    let used = upload.unwrap_or(0).saturating_add(download.unwrap_or(0));
    let total = info.get("total").and_then(Value::as_u64).filter(|&v| v > 0);
    let fallback_remaining = info.get("remainingBytes").and_then(Value::as_u64);

    let remaining = if let Some(total_bytes) = total {
        if has_used {
            total_bytes.saturating_sub(used)
        } else {
            total_bytes
        }
    } else if let Some(rem) = fallback_remaining {
        rem
    } else {
        return palette.dim("-");
    };

    let text = if let Some(total_bytes) = total {
        format!(
            "{} / {}",
            format_traffic_bytes(remaining),
            format_traffic_bytes(total_bytes)
        )
    } else {
        format_traffic_bytes(remaining)
    };

    if remaining == 0 {
        return palette.red(&text);
    }
    if let Some(total_bytes) = total {
        let pct = (remaining as f64 / total_bytes as f64) * 100.0;
        if pct <= 5.0 {
            return palette.red(&text);
        }
        if pct <= 20.0 {
            return palette.yellow(&text);
        }
    }
    palette.green(&text)
}

pub fn format_expire_time(info: Option<&Value>, now_secs: i64, lang: Lang, palette: Palette) -> String {
    let Some(info) = info.filter(|v| v.is_object()) else {
        return palette.dim("-");
    };

    let expire_at = info.get("expireAt").and_then(Value::as_u64).filter(|&v| v > 0);
    let never_expires = info.get("neverExpires").and_then(Value::as_bool).unwrap_or(false) && expire_at.is_none();

    if never_expires {
        return palette.green(lang.tr("长期有效", "Never"));
    }

    let Some(raw_ts) = expire_at else {
        return palette.dim("-");
    };
    let Some(secs) = normalize_timestamp_secs(raw_ts) else {
        return palette.dim("-");
    };
    let Some(date) = chrono::DateTime::from_timestamp(secs, 0)
        .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
    else {
        return palette.dim("-");
    };

    let diff_secs = secs - now_secs;
    if diff_secs <= 0 {
        return palette.red(&format!("{date} ({})", lang.tr("已过期", "expired")));
    }

    let days_left = (diff_secs + 86_399) / 86_400;
    let label = if lang == Lang::Zh {
        format!("{date} ({days_left} 天后)")
    } else {
        format!("{date} ({days_left}d)")
    };
    if days_left <= 7 { palette.yellow(&label) } else { label }
}

pub fn format_relative_time(ts: Option<u64>, now_secs: i64, lang: Lang) -> String {
    let Some(raw) = ts.filter(|&v| v > 0) else {
        return "-".to_string();
    };
    let Some(secs) = normalize_timestamp_secs(raw) else {
        return "-".to_string();
    };
    let elapsed = now_secs - secs;
    if elapsed < 60 {
        return lang.tr("刚刚", "just now").to_string();
    }
    if elapsed < 3_600 {
        let mins = elapsed / 60;
        return if lang == Lang::Zh {
            format!("{mins} 分钟前")
        } else {
            format!("{mins}m ago")
        };
    }
    if elapsed < 86_400 {
        let hours = elapsed / 3_600;
        return if lang == Lang::Zh {
            format!("{hours} 小时前")
        } else {
            format!("{hours}h ago")
        };
    }
    if elapsed < 30 * 86_400 {
        let days = elapsed / 86_400;
        return if lang == Lang::Zh {
            format!("{days} 天前")
        } else {
            format!("{days}d ago")
        };
    }
    if elapsed < 365 * 86_400 {
        let months = elapsed / (30 * 86_400);
        return if lang == Lang::Zh {
            format!("{months} 个月前")
        } else {
            format!("{months}mo ago")
        };
    }
    let years = elapsed / (365 * 86_400);
    if lang == Lang::Zh {
        format!("{years} 年前")
    } else {
        format!("{years}y ago")
    }
}

pub fn format_uptime(secs: u64, lang: Lang) -> String {
    if secs < 60 {
        return if lang == Lang::Zh {
            format!("{secs} 秒")
        } else {
            format!("{secs}s")
        };
    }
    let mins = secs / 60;
    if mins < 60 {
        let rem = secs % 60;
        return if lang == Lang::Zh {
            format!("{mins} 分 {rem} 秒")
        } else {
            format!("{mins}m {rem}s")
        };
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    if hours < 24 {
        return if lang == Lang::Zh {
            format!("{hours} 小时 {rem_mins} 分")
        } else {
            format!("{hours}h {rem_mins}m")
        };
    }
    let days = hours / 24;
    let rem_hours = hours % 24;
    if lang == Lang::Zh {
        format!("{days} 天 {rem_hours} 小时")
    } else {
        format!("{days}d {rem_hours}h")
    }
}

pub fn url_encode_query(value: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}
