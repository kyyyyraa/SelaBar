use crate::backend::lrc::urlencode;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const TRANSLATE_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LangOption {
    pub code: &'static str,
    pub name: &'static str,
}

pub const SOURCE_LANGS: &[LangOption] = &[
    LangOption { code: "auto", name: "Auto" },
    LangOption { code: "id", name: "Indonesian" },
    LangOption { code: "en", name: "English" },
    LangOption { code: "ja", name: "Japanese" },
    LangOption { code: "ko", name: "Korean" },
    LangOption { code: "zh-CN", name: "Chinese" },
    LangOption { code: "ar", name: "Arabic" },
    LangOption { code: "es", name: "Spanish" },
    LangOption { code: "fr", name: "French" },
    LangOption { code: "de", name: "German" },
    LangOption { code: "ru", name: "Russian" },
    LangOption { code: "th", name: "Thai" },
    LangOption { code: "vi", name: "Vietnamese" },
    LangOption { code: "ms", name: "Malay" },
    LangOption { code: "nl", name: "Dutch" },
    LangOption { code: "it", name: "Italian" },
    LangOption { code: "pt", name: "Portuguese" },
    LangOption { code: "jw", name: "Javanese" },
    LangOption { code: "su", name: "Sundanese" },
];

pub const TARGET_LANGS: &[LangOption] = &[
    LangOption { code: "id", name: "Indonesian" },
    LangOption { code: "en", name: "English" },
    LangOption { code: "ja", name: "Japanese" },
    LangOption { code: "ko", name: "Korean" },
    LangOption { code: "zh-CN", name: "Chinese" },
    LangOption { code: "ar", name: "Arabic" },
    LangOption { code: "es", name: "Spanish" },
    LangOption { code: "fr", name: "French" },
    LangOption { code: "de", name: "German" },
    LangOption { code: "ru", name: "Russian" },
    LangOption { code: "th", name: "Thai" },
    LangOption { code: "vi", name: "Vietnamese" },
    LangOption { code: "ms", name: "Malay" },
    LangOption { code: "nl", name: "Dutch" },
    LangOption { code: "it", name: "Italian" },
    LangOption { code: "pt", name: "Portuguese" },
    LangOption { code: "jw", name: "Javanese" },
    LangOption { code: "su", name: "Sundanese" },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslateOutput {
    pub translated: String,
    pub detected_lang: Option<String>,
    pub provider: String,
}

pub fn lang_name(code: &str) -> &'static str {
    let norm = normalize_detected_code(code);
    SOURCE_LANGS
        .iter()
        .find(|l| l.code.eq_ignore_ascii_case(&norm))
        .map(|l| l.name)
        .unwrap_or("Unknown")
}

pub fn normalize_detected_code(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let low = trimmed.to_ascii_lowercase();
    if low == "auto" {
        return "auto".to_string();
    }
    if low == "zh" || low == "zh-cn" || low == "zh-hans" {
        return "zh-CN".to_string();
    }
    if low == "jv" {
        return "jw".to_string();
    }
    if let Some(exact) = SOURCE_LANGS.iter().find(|l| l.code.eq_ignore_ascii_case(&low)) {
        return exact.code.to_string();
    }
    if let Some((base, _)) = low.split_once('-') {
        if let Some(found) = SOURCE_LANGS.iter().find(|l| l.code.eq_ignore_ascii_case(base)) {
            return found.code.to_string();
        }
    }
    trimmed.to_string()
}

fn cycle_lang(list: &[LangOption], cur: &str, avoid: &str, delta: isize) -> &'static str {
    let len = list.len() as isize;
    if len == 0 {
        return "en";
    }
    let cur_idx = list
        .iter()
        .position(|l| l.code.eq_ignore_ascii_case(cur))
        .unwrap_or(0) as isize;
    let avoid_norm = normalize_detected_code(avoid);
    let step = if delta >= 0 { 1 } else { -1 };
    let mut idx = cur_idx;
    for _ in 0..list.len() {
        idx = (idx + step).rem_euclid(len);
        let candidate = list[idx as usize].code;
        if candidate == "auto" || !candidate.eq_ignore_ascii_case(&avoid_norm) {
            return candidate;
        }
    }
    list[cur_idx as usize].code
}

pub fn cycle_source_lang(cur: &str, tgt: &str, delta: isize) -> &'static str {
    cycle_lang(SOURCE_LANGS, cur, tgt, delta)
}

pub fn cycle_target_lang(cur: &str, src: &str, delta: isize) -> &'static str {
    cycle_lang(TARGET_LANGS, cur, src, delta)
}

fn shared_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    match CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(TRANSLATE_UA)
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(8))
            .pool_max_idle_per_host(4)
            .build()
            .map_err(|e| format!("http client gagal: {e}"))
    }) {
        Ok(c) => Ok(c),
        Err(e) => Err(e.clone()),
    }
}

fn translate_cache() -> &'static Mutex<HashMap<(String, String, String), TranslateOutput>> {
    static CACHE: OnceLock<Mutex<HashMap<(String, String, String), TranslateOutput>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn parse_clients5_response(v: &Value, explicit_src: bool) -> Option<(String, Option<String>)> {
    let arr = v.as_array()?;
    if arr.is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut detected: Option<String> = None;

    for item in arr {
        if let Some(pair) = item.as_array() {
            if let Some(text) = pair.first().and_then(|x| x.as_str()) {
                out.push_str(text);
            }
            if detected.is_none() {
                if let Some(lang) = pair.get(1).and_then(|x| x.as_str()) {
                    let norm = normalize_detected_code(lang);
                    if !norm.is_empty() && norm != "auto" {
                        detected = Some(norm);
                    }
                }
            }
        } else if let Some(text) = item.as_str() {
            out.push_str(text);
        }
    }

    if out.trim().is_empty() {
        return None;
    }
    if explicit_src && detected.is_none() {
        detected = None;
    }
    Some((out, detected))
}

pub fn parse_gtx_response(v: &Value) -> Option<(String, Option<String>)> {
    let arr = v.as_array()?;
    let segments = arr.first()?.as_array()?;
    let mut out = String::new();
    for seg in segments {
        if let Some(part) = seg.as_array().and_then(|s| s.first()).and_then(|x| x.as_str()) {
            out.push_str(part);
        }
    }
    if out.trim().is_empty() {
        return None;
    }
    let detected = arr
        .get(2)
        .and_then(|x| x.as_str())
        .map(normalize_detected_code)
        .filter(|s| !s.is_empty() && s != "auto");
    Some((out, detected))
}

pub fn parse_mymemory_response(v: &Value) -> Option<String> {
    if v.get("quotaFinished").and_then(|x| x.as_bool()) == Some(true) {
        return None;
    }
    let text = v
        .get("responseData")
        .and_then(|d| d.get("translatedText"))
        .and_then(|x| x.as_str())?
        .trim()
        .to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

pub async fn translate_text(text: &str, src: &str, tgt: &str) -> Result<TranslateOutput, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(TranslateOutput {
            translated: String::new(),
            detected_lang: None,
            provider: "Google Translate".to_string(),
        });
    }

    let norm_src = if src.trim().is_empty() {
        "auto".to_string()
    } else {
        normalize_detected_code(src)
    };
    let norm_tgt = {
        let t = normalize_detected_code(tgt);
        if t.is_empty() || t == "auto" {
            "id".to_string()
        } else {
            t
        }
    };

    if norm_src != "auto" && norm_src.eq_ignore_ascii_case(&norm_tgt) {
        return Ok(TranslateOutput {
            translated: text.to_string(),
            detected_lang: Some(norm_src),
            provider: "Google Translate".to_string(),
        });
    }

    let cache_key = (norm_src.clone(), norm_tgt.clone(), text.to_string());
    if let Ok(guard) = translate_cache().lock() {
        if let Some(hit) = guard.get(&cache_key) {
            return Ok(hit.clone());
        }
    }

    let client = shared_client()?;
    let encoded = urlencode(text);
    let mut last_err;

    // Primary: Google Translate dict-chrome-ex endpoint
    let c5_url = format!(
        "https://clients5.google.com/translate_a/t?client=dict-chrome-ex&sl={}&tl={}&q={}",
        urlencode(&norm_src),
        urlencode(&norm_tgt),
        encoded
    );
    match client.get(&c5_url).send().await {
        Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
            Ok(json) => {
                if let Some((translated, detected_lang)) =
                    parse_clients5_response(&json, norm_src != "auto")
                {
                    let res = TranslateOutput {
                        translated,
                        detected_lang,
                        provider: "Google Translate".to_string(),
                    };
                    store_cache(cache_key, res.clone());
                    return Ok(res);
                }
                last_err = "Respon terjemahan kosong.".to_string();
            }
            Err(e) => last_err = format!("Gagal membaca respon Google Translate: {e}"),
        },
        Ok(resp) => last_err = format!("Google Translate HTTP {}", resp.status()),
        Err(e) => last_err = format!("Koneksi Google Translate gagal: {e}"),
    }

    // Fallback #1: Google Translate gtx single endpoint
    let gtx_url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl={}&tl={}&dt=t&q={}",
        urlencode(&norm_src),
        urlencode(&norm_tgt),
        encoded
    );
    match client.get(&gtx_url).send().await {
        Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
            Ok(json) => {
                if let Some((translated, detected_lang)) = parse_gtx_response(&json) {
                    let res = TranslateOutput {
                        translated,
                        detected_lang,
                        provider: "Google Translate".to_string(),
                    };
                    store_cache(cache_key, res.clone());
                    return Ok(res);
                }
            }
            Err(e) => last_err = format!("Fallback GTX JSON error: {e}"),
        },
        Ok(resp) => last_err = format!("Fallback GTX HTTP {}", resp.status()),
        Err(e) => last_err = format!("Fallback GTX gagal: {e}"),
    }

    // Fallback #2: MyMemory (when explicit source & <= 500 chars)
    if norm_src != "auto" && text.chars().count() <= 500 {
        let mm_url = format!(
            "https://api.mymemory.translated.net/get?q={}&langpair={}|{}",
            encoded,
            urlencode(&norm_src),
            urlencode(&norm_tgt)
        );
        if let Ok(resp) = client.get(&mm_url).send().await {
            if resp.status().is_success() {
                if let Ok(json) = resp.json::<Value>().await {
                    if let Some(translated) = parse_mymemory_response(&json) {
                        let res = TranslateOutput {
                            translated,
                            detected_lang: Some(norm_src),
                            provider: "MyMemory".to_string(),
                        };
                        store_cache(cache_key, res.clone());
                        return Ok(res);
                    }
                }
            }
        }
    }

    Err(if last_err.is_empty() {
        "Gagal menerjemahkan teks.".to_string()
    } else {
        last_err
    })
}

fn store_cache(key: (String, String, String), val: TranslateOutput) {
    if let Ok(mut guard) = translate_cache().lock() {
        if guard.len() >= 128 {
            guard.clear();
        }
        guard.insert(key, val);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_clients5_auto_and_explicit() {
        let auto_v = json!([["Halo dunia!", "en"]]);
        let (t1, d1) = parse_clients5_response(&auto_v, false).expect("auto shape");
        assert_eq!(t1, "Halo dunia!");
        assert_eq!(d1.as_deref(), Some("en"));

        let exp_v = json!(["Selamat pagi!\nSampai jumpa."]);
        let (t2, d2) = parse_clients5_response(&exp_v, true).expect("explicit shape");
        assert_eq!(t2, "Selamat pagi!\nSampai jumpa.");
        assert_eq!(d2, None);
    }

    #[test]
    fn parse_gtx_multisegment_and_lang() {
        let gtx_v = json!([
            [
                ["おはよう！\n", "Good morning!\n", null, null, 10],
                ["駅で会いましょう。", "See you at the station.", null, null, 3]
            ],
            null,
            "en"
        ]);
        let (t, d) = parse_gtx_response(&gtx_v).expect("gtx shape");
        assert_eq!(t, "おはよう！\n駅で会いましょう。");
        assert_eq!(d.as_deref(), Some("en"));
    }

    #[test]
    fn normalize_codes_maps_variants() {
        assert_eq!(normalize_detected_code("zh-cn"), "zh-CN");
        assert_eq!(normalize_detected_code("zh"), "zh-CN");
        assert_eq!(normalize_detected_code("jv"), "jw");
        assert_eq!(normalize_detected_code("en-US"), "en");
        assert_eq!(lang_name("ja"), "Japanese");
    }

    #[test]
    fn cycle_langs_wrap_and_skip_duplicate() {
        assert_eq!(cycle_source_lang("auto", "id", 1), "en");
        assert_eq!(cycle_source_lang("auto", "id", -1), "su");
        assert_eq!(cycle_target_lang("id", "en", 1), "ja");
        assert_eq!(cycle_target_lang("su", "id", 1), "en");
    }
}
