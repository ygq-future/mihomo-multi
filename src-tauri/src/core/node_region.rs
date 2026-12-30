//! Node region classification, traffic multiplier parsing, and composite
//! candidate scoring for same-region auto-heal selection.

use std::cmp::Ordering;

/// Canonical region rule aligned with `src/utils/proxy.ts`.
struct RegionRule {
    code: &'static str,
    keywords: &'static [&'static str],
}

const REGION_RULES: &[RegionRule] = &[
    RegionRule {
        code: "HK",
        keywords: &["香港", "hk", "hong kong", "hongkong", "hkg"],
    },
    RegionRule {
        code: "MO",
        keywords: &["澳门", "澳門", "mo", "macau", "macao", "mfm"],
    },
    RegionRule {
        code: "TW",
        keywords: &["台湾", "台灣", "tw", "taiwan", "tpe", "台北", "臺北", "高雄", "台中"],
    },
    RegionRule {
        code: "JP",
        keywords: &[
            "日本", "jp", "jpn", "japan", "tokyo", "osaka", "nrt", "kix", "东京", "大阪", "埼玉", "千叶",
        ],
    },
    RegionRule {
        code: "US",
        keywords: &[
            "美国",
            "美國",
            "us",
            "usa",
            "united states",
            "america",
            "los angeles",
            "san jose",
            "new york",
            "seattle",
            "chicago",
            "dallas",
            "miami",
            "ashburn",
            "phoenix",
            "silicon valley",
            "洛杉矶",
            "圣何塞",
            "纽约",
            "硅谷",
            "西雅图",
            "芝加哥",
            "达拉斯",
            "迈阿密",
            "凤凰城",
            "华盛顿",
            "波特兰",
        ],
    },
    RegionRule {
        code: "SG",
        keywords: &["新加坡", "sg", "sgp", "singapore", "sin", "狮城", "坡县"],
    },
    RegionRule {
        code: "KR",
        keywords: &[
            "韩国",
            "韓國",
            "kr",
            "kor",
            "korea",
            "south korea",
            "seoul",
            "icn",
            "busan",
            "首尔",
            "釜山",
            "春川",
        ],
    },
    RegionRule {
        code: "UK",
        keywords: &[
            "英国",
            "英國",
            "uk",
            "gb",
            "gbr",
            "united kingdom",
            "great britain",
            "britain",
            "england",
            "london",
            "manchester",
            "lhr",
            "伦敦",
            "曼彻斯特",
        ],
    },
    RegionRule {
        code: "DE",
        keywords: &[
            "德国",
            "德國",
            "de",
            "deu",
            "germany",
            "frankfurt",
            "berlin",
            "munich",
            "fra",
            "法兰克福",
            "柏林",
            "慕尼黑",
            "纽伦堡",
        ],
    },
    RegionRule {
        code: "FR",
        keywords: &[
            "法国",
            "法國",
            "fr",
            "france",
            "paris",
            "marseille",
            "cdg",
            "巴黎",
            "马赛",
        ],
    },
    RegionRule {
        code: "CA",
        keywords: &[
            "加拿大",
            "ca",
            "can",
            "canada",
            "toronto",
            "vancouver",
            "montreal",
            "yyz",
            "yvr",
            "多伦多",
            "温哥华",
            "蒙特利尔",
        ],
    },
    RegionRule {
        code: "AU",
        keywords: &[
            "澳大利亚",
            "澳洲",
            "au",
            "aus",
            "australia",
            "sydney",
            "melbourne",
            "brisbane",
            "perth",
            "syd",
            "mel",
            "悉尼",
            "墨尔本",
            "布里斯班",
            "珀斯",
        ],
    },
    RegionRule {
        code: "NL",
        keywords: &[
            "荷兰",
            "荷蘭",
            "nl",
            "nld",
            "netherlands",
            "holland",
            "amsterdam",
            "ams",
            "阿姆斯特丹",
        ],
    },
    RegionRule {
        code: "RU",
        keywords: &[
            "俄罗斯",
            "俄羅斯",
            "俄国",
            "ru",
            "rus",
            "russia",
            "moscow",
            "saint petersburg",
            "莫斯科",
            "圣彼得堡",
            "伯力",
            "海参崴",
        ],
    },
    RegionRule {
        code: "IN",
        keywords: &[
            "印度",
            "in",
            "ind",
            "india",
            "mumbai",
            "delhi",
            "bangalore",
            "chennai",
            "孟买",
            "新德里",
            "班加罗尔",
        ],
    },
    RegionRule {
        code: "TR",
        keywords: &[
            "土耳其",
            "tr",
            "tur",
            "turkey",
            "turkiye",
            "türkiye",
            "istanbul",
            "ankara",
            "ist",
            "伊斯坦布尔",
        ],
    },
    RegionRule {
        code: "AE",
        keywords: &[
            "阿联酋",
            "阿聯酋",
            "ae",
            "uae",
            "dubai",
            "abu dhabi",
            "dxb",
            "迪拜",
            "阿布扎比",
        ],
    },
    RegionRule {
        code: "AR",
        keywords: &["阿根廷", "ar", "arg", "argentina", "buenos aires", "布宜诺斯艾利斯"],
    },
    RegionRule {
        code: "UA",
        keywords: &["乌克兰", "烏克蘭", "ua", "ukr", "ukraine", "kyiv", "kiev", "基辅"],
    },
    RegionRule {
        code: "MY",
        keywords: &[
            "马来西亚",
            "馬來西亞",
            "马来",
            "馬來",
            "大马",
            "my",
            "mys",
            "malaysia",
            "kuala lumpur",
            "kul",
            "吉隆坡",
        ],
    },
    RegionRule {
        code: "TH",
        keywords: &["泰国", "泰國", "th", "tha", "thailand", "bangkok", "bkk", "曼谷"],
    },
    RegionRule {
        code: "VN",
        keywords: &["越南", "vn", "vnm", "vietnam", "ho chi minh", "hanoi", "胡志明", "河内"],
    },
    RegionRule {
        code: "PH",
        keywords: &[
            "菲律宾",
            "菲律賓",
            "ph",
            "phl",
            "philippines",
            "manila",
            "mnl",
            "马尼拉",
        ],
    },
    RegionRule {
        code: "ID",
        keywords: &[
            "印度尼西亚",
            "印尼",
            "id",
            "idn",
            "indonesia",
            "jakarta",
            "cgk",
            "雅加达",
        ],
    },
    RegionRule {
        code: "BR",
        keywords: &[
            "巴西",
            "br",
            "bra",
            "brazil",
            "brasil",
            "sao paulo",
            "são paulo",
            "圣保罗",
        ],
    },
    RegionRule {
        code: "MX",
        keywords: &["墨西哥", "mx", "mex", "mexico", "queretaro"],
    },
    RegionRule {
        code: "CL",
        keywords: &["智利", "cl", "chl", "chile", "santiago", "圣地亚哥"],
    },
    RegionRule {
        code: "CO",
        keywords: &["哥伦比亚", "哥倫比亞", "co", "col", "colombia", "bogota", "波哥大"],
    },
    RegionRule {
        code: "PE",
        keywords: &["秘鲁", "秘魯", "pe", "per", "peru", "lima", "利马"],
    },
    RegionRule {
        code: "IT",
        keywords: &[
            "意大利",
            "義大利",
            "it",
            "ita",
            "italy",
            "milan",
            "rome",
            "米兰",
            "罗马",
        ],
    },
    RegionRule {
        code: "ES",
        keywords: &[
            "西班牙",
            "es",
            "esp",
            "spain",
            "madrid",
            "barcelona",
            "马德里",
            "巴塞罗那",
        ],
    },
    RegionRule {
        code: "PT",
        keywords: &["葡萄牙", "pt", "prt", "portugal", "lisbon", "里斯本"],
    },
    RegionRule {
        code: "CH",
        keywords: &[
            "瑞士",
            "ch",
            "che",
            "switzerland",
            "zurich",
            "geneva",
            "苏黎世",
            "日内瓦",
        ],
    },
    RegionRule {
        code: "SE",
        keywords: &["瑞典", "se", "swe", "sweden", "stockholm", "斯德哥尔摩"],
    },
    RegionRule {
        code: "NO",
        keywords: &["挪威", "no", "nor", "norway", "oslo", "奥斯陆"],
    },
    RegionRule {
        code: "FI",
        keywords: &["芬兰", "芬蘭", "fi", "fin", "finland", "helsinki", "赫尔辛基"],
    },
    RegionRule {
        code: "DK",
        keywords: &["丹麦", "丹麥", "dk", "dnk", "denmark", "copenhagen", "哥本哈根"],
    },
    RegionRule {
        code: "PL",
        keywords: &["波兰", "波蘭", "pl", "pol", "poland", "warsaw", "华沙"],
    },
    RegionRule {
        code: "AT",
        keywords: &["奥地利", "奧地利", "at", "aut", "austria", "vienna", "维也纳"],
    },
    RegionRule {
        code: "BE",
        keywords: &["比利时", "比利時", "be", "bel", "belgium", "brussels", "布鲁塞尔"],
    },
    RegionRule {
        code: "IE",
        keywords: &["爱尔兰", "愛爾蘭", "ie", "irl", "ireland", "dublin", "都柏林"],
    },
    RegionRule {
        code: "CZ",
        keywords: &["捷克", "cz", "cze", "czech", "czechia", "prague", "布拉格"],
    },
    RegionRule {
        code: "RO",
        keywords: &[
            "罗马尼亚",
            "羅馬尼亞",
            "ro",
            "rou",
            "romania",
            "bucharest",
            "布加勒斯特",
        ],
    },
    RegionRule {
        code: "HU",
        keywords: &["匈牙利", "hu", "hun", "hungary", "budapest", "布达佩斯"],
    },
    RegionRule {
        code: "GR",
        keywords: &["希腊", "希臘", "gr", "grc", "greece", "athens", "雅典"],
    },
    RegionRule {
        code: "BG",
        keywords: &["保加利亚", "保加利亞", "bg", "bgr", "bulgaria", "sofia", "索菲亚"],
    },
    RegionRule {
        code: "LU",
        keywords: &["卢森堡", "盧森堡", "lu", "lux", "luxembourg"],
    },
    RegionRule {
        code: "IS",
        keywords: &["冰岛", "冰島", "is", "isl", "iceland", "reykjavik", "雷克雅未克"],
    },
    RegionRule {
        code: "IL",
        keywords: &["以色列", "il", "isr", "israel", "tel aviv", "特拉维夫"],
    },
    RegionRule {
        code: "SA",
        keywords: &["沙特", "沙特阿拉伯", "sa", "sau", "saudi", "riyadh", "利雅得"],
    },
    RegionRule {
        code: "ZA",
        keywords: &["南非", "za", "zaf", "south africa", "johannesburg", "约翰内斯堡"],
    },
    RegionRule {
        code: "EG",
        keywords: &["埃及", "eg", "egy", "egypt", "cairo", "开罗"],
    },
    RegionRule {
        code: "NG",
        keywords: &["尼日利亚", "尼日利亞", "ng", "nga", "nigeria", "lagos", "拉各斯"],
    },
    RegionRule {
        code: "NZ",
        keywords: &["新西兰", "紐西蘭", "nz", "nzl", "new zealand", "auckland", "奥克兰"],
    },
    RegionRule {
        code: "PK",
        keywords: &["巴基斯坦", "pk", "pak", "pakistan", "karachi", "lahore"],
    },
    RegionRule {
        code: "BD",
        keywords: &["孟加拉", "孟加拉国", "bd", "bgd", "bangladesh", "dhaka"],
    },
    RegionRule {
        code: "KZ",
        keywords: &["哈萨克斯坦", "哈薩克", "kz", "kaz", "kazakhstan", "almaty"],
    },
    RegionRule {
        code: "KH",
        keywords: &["柬埔寨", "kh", "khm", "cambodia", "phnom penh", "金边"],
    },
    RegionRule {
        code: "MM",
        keywords: &["缅甸", "緬甸", "mm", "mmr", "myanmar", "yangon"],
    },
    RegionRule {
        code: "NP",
        keywords: &["尼泊尔", "尼泊爾", "np", "npl", "nepal", "kathmandu"],
    },
    RegionRule {
        code: "AQ",
        keywords: &["南极", "南極", "aq", "antarctica"],
    },
    RegionRule {
        code: "CN",
        keywords: &["中国", "cn", "china", "回国", "北京", "上海", "广州", "深圳"],
    },
];

pub const REGION_OTHER: &str = "OTHER";

/// Decodes the first regional-indicator emoji flag pair (e.g. `🇭🇰` -> `"HK"`) if it maps
/// to a known `REGION_RULES` entry (`GB` is normalized to `UK` to match the frontend).
fn extract_flag_emoji_code(node_name: &str) -> Option<&'static str> {
    let mut prev_ri: Option<u32> = None;
    for ch in node_name.chars() {
        let cp = ch as u32;
        if (0x1F1E6..=0x1F1FF).contains(&cp) {
            if let Some(first) = prev_ri {
                let c1 = u8::try_from(first - 0x1F1E6).ok()? + b'A';
                let c2 = u8::try_from(cp - 0x1F1E6).ok()? + b'A';
                let pair = [c1, c2];
                let code = match &pair {
                    b"GB" => "UK",
                    _ => std::str::from_utf8(&pair).ok()?,
                };
                if let Some(rule) = REGION_RULES.iter().find(|r| r.code == code) {
                    return Some(rule.code);
                }
                prev_ri = None;
            } else {
                prev_ri = Some(cp);
            }
        } else {
            prev_ri = None;
        }
    }
    None
}

fn matches_region_keyword(lower_name: &str, keyword: &str) -> bool {
    // Short ASCII codes (e.g. us/ar/ua/my/mo) require non-letter boundaries to avoid false
    // positives inside words like "cloudflare" or "mobile".
    if keyword.len() <= 3 && keyword.bytes().all(|b| b.is_ascii_lowercase()) {
        let bytes = lower_name.as_bytes();
        let kw_len = keyword.len();
        let mut search_from = 0;
        while let Some(rel) = lower_name[search_from..].find(keyword) {
            let idx = search_from + rel;
            let prev_ok = idx == 0 || !bytes[idx - 1].is_ascii_lowercase();
            let next_idx = idx + kw_len;
            let next_ok = next_idx == bytes.len() || !bytes[next_idx].is_ascii_lowercase();
            // Do not treat traffic/data size units like "520 GB" or "100GB" as Great Britain.
            let is_gigabyte_unit = keyword == "gb"
                && bytes[..idx]
                    .iter()
                    .rev()
                    .find(|b| !b.is_ascii_whitespace())
                    .is_some_and(u8::is_ascii_digit);
            if prev_ok && next_ok && !is_gigabyte_unit {
                return true;
            }
            search_from = idx + 1;
        }
        return false;
    }
    lower_name.contains(keyword)
}

/// Extracts the canonical region code (e.g. `"HK"`, `"JP"`, `"US"`, or `"OTHER"`)
/// using the exact same priority order as the frontend (`src/utils/proxy.ts`).
#[must_use]
pub fn extract_region_code(node_name: &str) -> &'static str {
    if node_name.trim().is_empty() {
        return REGION_OTHER;
    }
    if let Some(code) = extract_flag_emoji_code(node_name) {
        return code;
    }
    let lower = node_name.to_lowercase();
    for rule in REGION_RULES {
        if rule.keywords.iter().any(|kw| matches_region_keyword(&lower, kw)) {
            return rule.code;
        }
    }
    REGION_OTHER
}

/// Maximum multiplier accepted by the parser; guards against arch/crypto tokens like `x64`, `x86`, `x25519`.
const MAX_MULTIPLIER: f64 = 50.0;

fn is_multiplier_symbol(ch: char) -> bool {
    matches!(ch, 'x' | 'X' | '×' | '✕' | '✖' | '*')
}

fn is_ascii_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// Parses a decimal number starting at `chars[start]`.
/// Returns `(value, end_index, has_leading_zero_int)` where `has_leading_zero_int` is true
/// for zero-padded integers such as `01` or `02` (commonly node indices like `HK-X01`).
fn parse_number_at(chars: &[char], start: usize) -> Option<(f64, usize, bool)> {
    if start >= chars.len() || !chars[start].is_ascii_digit() {
        return None;
    }
    let mut i = start;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
    }
    let int_end = i;
    let mut has_dot = false;
    if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1].is_ascii_digit() {
        has_dot = true;
        i += 1;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
    }
    let has_leading_zero_int = !has_dot && (int_end - start) >= 2 && chars[start] == '0';
    let s: String = chars[start..i].iter().collect();
    let val = s.parse::<f64>().ok()?;
    Some((val, i, has_leading_zero_int))
}

/// Extracts the traffic billing multiplier embedded in a proxy node name.
///
/// Supports suffix and prefix notations in both ASCII/Unicode and Chinese:
/// - `3x`, `5X`, `2.5×`, `0.5x`, `0.2x`, `0.0x`
/// - `x0.5`, `X0.25`, `×3`, `x2`
/// - `3倍`, `3倍率`, `0.5倍率`, `1.5倍流量`, `倍率3`, `倍率:0.5`, `倍率：2.5`
///
/// Defaults to `1.0` when no multiplier marker is found, and rejects common false positives
/// such as `HK-X01`, `EX02`, `Xray`, `x86_64`, `x25519`, `0x1F`, `2x10G`, and `2倍速`.
#[must_use]
pub fn parse_node_multiplier(node_name: &str) -> f64 {
    let chars: Vec<char> = node_name.chars().collect();
    let len = chars.len();
    let mut explicit_cn_match: Option<f64> = None;
    let mut symbol_match: Option<f64> = None;

    let mut i = 0;
    while i < len {
        // 1. Prefix Chinese: `倍率` [sep] <num>
        if i + 1 < len && chars[i] == '倍' && chars[i + 1] == '率' {
            let mut j = i + 2;
            while j < len && matches!(chars[j], ' ' | ':' | '：' | '=' | '×' | '*' | 'x' | 'X') {
                j += 1;
            }
            if let Some((val, end, leading_zero)) = parse_number_at(&chars, j) {
                let next_ok = end == len || !is_ascii_word_char(chars[end]);
                if !leading_zero && next_ok && (0.0..=MAX_MULTIPLIER).contains(&val) {
                    explicit_cn_match = Some(val);
                    i = end;
                    continue;
                }
            }
        }

        // 2. Number followed by suffix (`倍`/`倍率`/`倍流量` or `x`/`X`/`×`/`✕`/`✖`)
        if chars[i].is_ascii_digit() {
            let prev_ok = i == 0 || (!chars[i - 1].is_ascii_alphanumeric() && chars[i - 1] != '.');
            if prev_ok && let Some((val, num_end, leading_zero)) = parse_number_at(&chars, i) {
                let mut s_idx = num_end;
                if s_idx < len && chars[s_idx] == ' ' {
                    s_idx += 1;
                }
                if s_idx < len && chars[s_idx] == '倍' {
                    // Reject "2倍速" (playback/speed wording rather than traffic multiplier)
                    let is_speed_word = s_idx + 1 < len && chars[s_idx + 1] == '速';
                    if !leading_zero && !is_speed_word && (0.0..=MAX_MULTIPLIER).contains(&val) {
                        explicit_cn_match = Some(val);
                        i = s_idx + 1;
                        continue;
                    }
                } else if s_idx < len && is_multiplier_symbol(chars[s_idx]) && chars[s_idx] != '*' {
                    let after = s_idx + 1;
                    let after_ok = after == len || !is_ascii_word_char(chars[after]);
                    if !leading_zero && after_ok && (0.0..=MAX_MULTIPLIER).contains(&val) {
                        symbol_match = Some(val);
                        i = after;
                        continue;
                    }
                }
            }
        }

        // 3. Prefix symbol (`x`/`X`/`×`/`✕`/`✖`/`*`) followed by number
        if is_multiplier_symbol(chars[i]) {
            let prev_ok = i == 0 || !is_ascii_word_char(chars[i - 1]);
            if prev_ok {
                let mut n_idx = i + 1;
                if n_idx < len && chars[n_idx] == ' ' {
                    n_idx += 1;
                }
                if let Some((val, end, leading_zero)) = parse_number_at(&chars, n_idx) {
                    let after_ok = end == len || !is_ascii_word_char(chars[end]);
                    // Reject bare `x0` without a decimal point (e.g. node code `HK-X0`),
                    // while allowing `x0.5`, `x0.2`, `x0.0`, `x2`, `x3`, etc.
                    let is_bare_zero_int = val == 0.0 && !chars[n_idx..end].contains(&'.');
                    if !leading_zero && !is_bare_zero_int && after_ok && (0.0..=MAX_MULTIPLIER).contains(&val) {
                        symbol_match = Some(val);
                        i = end;
                        continue;
                    }
                }
            }
        }

        i += 1;
    }

    explicit_cn_match.or(symbol_match).unwrap_or(1.0)
}

/// Piecewise effective latency cost (lower is better):
/// - `<= 300ms`: linear `1.0x` (normal green/yellow zone, aligned with UI latency thresholds)
/// - `300..=600ms`: `1.5x` slope (sluggish zone, starts yielding to low-latency mild-multiplier nodes)
/// - `> 600ms`: `2.5x` slope (congested zone, strongly demoted so fast 2x/3x nodes can take over)
#[must_use]
pub fn effective_latency_cost(latency_ms: u32) -> f64 {
    let l = f64::from(latency_ms);
    if l <= 300.0 {
        l
    } else if l <= 600.0 {
        300.0 + 1.5 * (l - 300.0)
    } else {
        750.0 + 2.5 * (l - 600.0)
    }
}

/// Tiered traffic multiplier penalty in effective-millisecond equivalents (lower is better):
/// - `< 1.0x` (e.g. `0.5x`, `0.2x`): modest bonus up to `-30` (prefers cheaper node on near-ties
///   without sacrificing noticeably faster `1x` nodes)
/// - `1.0x`: baseline (`0`)
/// - `1.0x..=1.5x`: `+240 * (m - 1.0)` (`1.5x` => `+120`)
/// - `1.5x..=2.0x`: `120 + 460 * (m - 1.5)` (`2.0x` => `+350`, loses to `1x` up to ~366ms)
/// - `> 2.0x`: `350 + 350 * (m - 2.0)` (`3.0x` => `+700`, `5.0x` => `+1400`, emergency fallback
///   only when `1x` degrades past ~600ms / ~880ms respectively)
#[must_use]
pub fn multiplier_penalty(multiplier: f64) -> f64 {
    let m = if multiplier.is_finite() {
        multiplier.clamp(0.0, MAX_MULTIPLIER)
    } else {
        1.0
    };
    if m < 1.0 {
        -30.0 * (1.0 - m)
    } else if m <= 1.5 {
        240.0 * (m - 1.0)
    } else if m <= 2.0 {
        120.0 + 460.0 * (m - 1.5)
    } else {
        350.0 + 350.0 * (m - 2.0)
    }
}

/// Computes the composite auto-heal ranking score for a reachable node (lower is better).
#[must_use]
pub fn score_node_candidate(latency_ms: u32, multiplier: f64) -> f64 {
    effective_latency_cost(latency_ms) + multiplier_penalty(multiplier)
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScoredNodeCandidate {
    pub profile_id: String,
    pub profile_name: String,
    pub node_name: String,
    pub runtime_name: String,
    pub latency_ms: u32,
    pub multiplier: f64,
    pub score: f64,
}

/// Sorts reachable candidates from best (lowest score) to worst with deterministic tie-breakers:
/// 1. Lower composite score (`effective_latency_cost + multiplier_penalty`)
/// 2. Lower multiplier
/// 3. Lower raw latency
/// 4. Same profile as the port's previous primary node
/// 5. Lexicographical `(profile_id, node_name)`
pub fn sort_scored_candidates(candidates: &mut [ScoredNodeCandidate], preferred_profile_id: &str) {
    candidates.sort_by(|a, b| {
        const EPS: f64 = 1e-6;
        let score_diff = a.score - b.score;
        if score_diff.abs() > EPS {
            return score_diff.partial_cmp(&0.0).unwrap_or(Ordering::Equal);
        }
        let mult_diff = a.multiplier - b.multiplier;
        if mult_diff.abs() > EPS {
            return mult_diff.partial_cmp(&0.0).unwrap_or(Ordering::Equal);
        }
        a.latency_ms
            .cmp(&b.latency_ms)
            .then_with(|| {
                let a_pref = a.profile_id == preferred_profile_id;
                let b_pref = b.profile_id == preferred_profile_id;
                b_pref.cmp(&a_pref)
            })
            .then_with(|| a.profile_id.cmp(&b.profile_id))
            .then_with(|| a.node_name.cmp(&b.node_name))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_region_from_emoji_and_keywords() {
        assert_eq!(extract_region_code("🇭🇰 香港 01 | IEPL"), "HK");
        assert_eq!(extract_region_code("🇬🇧 London-02"), "UK");
        assert_eq!(extract_region_code("JP-Tokyo-01"), "JP");
        assert_eq!(extract_region_code("洛杉矶 0.5x"), "US");
        assert_eq!(extract_region_code("狮城 3倍率"), "SG");
        // Word boundary guard: "cloudflare" contains "ar", "mobile" contains "mo"
        assert_eq!(extract_region_code("Cloudflare-Mobile-01"), REGION_OTHER);
        assert_eq!(extract_region_code("剩余流量：520 GB"), REGION_OTHER);
        assert_eq!(extract_region_code("GB-01"), "UK");
    }

    #[test]
    fn parses_diverse_multiplier_notations() {
        assert!((parse_node_multiplier("🇭🇰 香港 01 | IEPL") - 1.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇭🇰 香港 01 | 3x") - 3.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇭🇰 香港 02 [5X]") - 5.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇯🇵 日本-03 (0.5x)") - 0.5).abs() < 1e-9);
        assert!((parse_node_multiplier("🇯🇵 日本-04 x0.5") - 0.5).abs() < 1e-9);
        assert!((parse_node_multiplier("🇯🇵 日本-05 X0.25") - 0.25).abs() < 1e-9);
        assert!((parse_node_multiplier("🇸🇬 新加坡 ×0.2") - 0.2).abs() < 1e-9);
        assert!((parse_node_multiplier("🇸🇬 新加坡 2×") - 2.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇺🇸 美国 3倍率") - 3.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇺🇸 美国 【2.5倍】") - 2.5).abs() < 1e-9);
        assert!((parse_node_multiplier("🇺🇸 美国 倍率:3") - 3.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇺🇸 美国 倍率：0.5") - 0.5).abs() < 1e-9);
        assert!((parse_node_multiplier("🇭🇰 香港 0.1倍流量") - 0.1).abs() < 1e-9);
        assert!((parse_node_multiplier("🇭🇰 香港 0倍率") - 0.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇭🇰 香港 [0.0x]") - 0.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇭🇰 香港 [0x]") - 0.0).abs() < 1e-9);
    }

    #[test]
    fn avoids_multiplier_false_positives() {
        assert!((parse_node_multiplier("🇭🇰 HK-X01") - 1.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇭🇰 HK-EX02") - 1.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇺🇸 US-Xray-01") - 1.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇸🇬 SG x86_64") - 1.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇸🇬 SG x64") - 1.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇯🇵 JP x25519") - 1.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇯🇵 JP 0x1F") - 1.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇯🇵 JP 2x10G") - 1.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇭🇰 香港 2倍速") - 1.0).abs() < 1e-9);
        assert!((parse_node_multiplier("🇭🇰 香港-X0") - 1.0).abs() < 1e-9);
    }

    #[test]
    fn balances_latency_and_multiplier_ranking() {
        // 1x @ 180ms beats 3x @ 50ms and 5x @ 40ms
        assert!(score_node_candidate(180, 1.0) < score_node_candidate(50, 3.0));
        assert!(score_node_candidate(180, 1.0) < score_node_candidate(40, 5.0));

        // 1x @ 350ms still beats 2x @ 60ms, but 1x @ 420ms yields to 2x @ 60ms
        assert!(score_node_candidate(350, 1.0) < score_node_candidate(60, 2.0));
        assert!(score_node_candidate(60, 2.0) < score_node_candidate(420, 1.0));

        // 1x @ 500ms still beats 3x @ 50ms, but severely congested 1x @ 700ms yields to 3x @ 50ms
        assert!(score_node_candidate(500, 1.0) < score_node_candidate(50, 3.0));
        assert!(score_node_candidate(50, 3.0) < score_node_candidate(700, 1.0));

        // 0.5x wins near-tie (+10ms slower) over 1x, but loses when significantly slower (+70ms)
        assert!(score_node_candidate(95, 0.5) < score_node_candidate(85, 1.0));
        assert!(score_node_candidate(85, 1.0) < score_node_candidate(155, 0.5));
    }

    #[test]
    fn sorts_candidates_with_deterministic_tie_breakers() {
        let mut list = vec![
            ScoredNodeCandidate {
                profile_id: "p2".into(),
                profile_name: "P2".into(),
                node_name: "HK 3x".into(),
                runtime_name: "[P2] HK 3x".into(),
                latency_ms: 45,
                multiplier: 3.0,
                score: score_node_candidate(45, 3.0),
            },
            ScoredNodeCandidate {
                profile_id: "p2".into(),
                profile_name: "P2".into(),
                node_name: "HK-B".into(),
                runtime_name: "[P2] HK-B".into(),
                latency_ms: 120,
                multiplier: 1.0,
                score: score_node_candidate(120, 1.0),
            },
            ScoredNodeCandidate {
                profile_id: "p1".into(),
                profile_name: "P1".into(),
                node_name: "HK-A".into(),
                runtime_name: "[P1] HK-A".into(),
                latency_ms: 120,
                multiplier: 1.0,
                score: score_node_candidate(120, 1.0),
            },
            ScoredNodeCandidate {
                profile_id: "p2".into(),
                profile_name: "P2".into(),
                node_name: "HK x0.5".into(),
                runtime_name: "[P2] HK x0.5".into(),
                latency_ms: 130,
                multiplier: 0.5,
                score: score_node_candidate(130, 0.5),
            },
        ];

        sort_scored_candidates(&mut list, "p1");
        assert_eq!(list[0].node_name, "HK x0.5");
        assert_eq!(list[1].node_name, "HK-A");
        assert_eq!(list[2].node_name, "HK-B");
        assert_eq!(list[3].node_name, "HK 3x");
    }
}
