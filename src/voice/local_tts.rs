//! Local neural TTS discovery and synthesis via `sherpa-onnx-c-api.dll`
//! (Supertonic-3, Kokoro, Kitten, Matcha, VITS) and optional `piper.exe`.

use crate::voice::tts::VoiceInfo;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void, CStr, CString};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_FLAGS, LOAD_WITH_ALTERED_SEARCH_PATH,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalTtsKind {
    Supertonic,
    Kokoro,
    Kitten,
    Matcha,
    Vits,
    PiperCli,
}

impl LocalTtsKind {
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Supertonic => "supertonic",
            Self::Kokoro => "kokoro",
            Self::Kitten => "kitten",
            Self::Matcha => "matcha",
            Self::Vits => "vits",
            Self::PiperCli => "piper",
        }
    }

    pub fn display_prefix(&self) -> &'static str {
        match self {
            Self::Supertonic => "Supertonic",
            Self::Kokoro => "Kokoro",
            Self::Kitten => "Kitten",
            Self::Matcha => "Matcha",
            Self::Vits => "VITS",
            Self::PiperCli => "Piper",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LocalTtsModel {
    pub id: String,
    pub name: String,
    pub language: String,
    pub kind: LocalTtsKind,
    pub dir: PathBuf,
    pub source_hint: String,
    pub model: PathBuf,
    pub vocoder: Option<PathBuf>,
    pub voices: Option<PathBuf>,
    pub tokens: Option<PathBuf>,
    pub lexicon: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub duration_predictor: Option<PathBuf>,
    pub text_encoder: Option<PathBuf>,
    pub vector_estimator: Option<PathBuf>,
    pub tts_json: Option<PathBuf>,
    pub unicode_indexer: Option<PathBuf>,
    pub voice_style: Option<PathBuf>,
}

impl LocalTtsModel {
    pub fn to_voice_info(&self) -> VoiceInfo {
        VoiceInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            language: self.language.clone(),
        }
    }
}

// ============================================================================
// Exact sherpa-onnx v1.12.30 c-api.h structs
// ============================================================================

#[repr(C)]
struct SherpaOnnxOfflineTtsVitsModelConfig {
    model: *const c_char,
    lexicon: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    noise_scale: f32,
    noise_scale_w: f32,
    length_scale: f32,
    dict_dir: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineTtsMatchaModelConfig {
    acoustic_model: *const c_char,
    vocoder: *const c_char,
    lexicon: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    noise_scale: f32,
    length_scale: f32,
    dict_dir: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineTtsKokoroModelConfig {
    model: *const c_char,
    voices: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    length_scale: f32,
    dict_dir: *const c_char,
    lexicon: *const c_char,
    lang: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineTtsKittenModelConfig {
    model: *const c_char,
    voices: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    length_scale: f32,
    lexicon: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineTtsZipvoiceModelConfig {
    tokens: *const c_char,
    encoder: *const c_char,
    decoder: *const c_char,
    vocoder: *const c_char,
    data_dir: *const c_char,
    lexicon: *const c_char,
    feat_scale: f32,
    t_shift: f32,
    target_rms: f32,
    guidance_scale: f32,
}

#[repr(C)]
struct SherpaOnnxOfflineTtsPocketModelConfig {
    lm_flow: *const c_char,
    lm_main: *const c_char,
    encoder: *const c_char,
    decoder: *const c_char,
    text_conditioner: *const c_char,
    vocab_json: *const c_char,
    token_scores_json: *const c_char,
    voice_embedding_cache_capacity: i32,
}

#[repr(C)]
struct SherpaOnnxOfflineTtsSupertonicModelConfig {
    duration_predictor: *const c_char,
    text_encoder: *const c_char,
    vector_estimator: *const c_char,
    vocoder: *const c_char,
    tts_json: *const c_char,
    unicode_indexer: *const c_char,
    voice_style: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineTtsModelConfig {
    vits: SherpaOnnxOfflineTtsVitsModelConfig,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
    matcha: SherpaOnnxOfflineTtsMatchaModelConfig,
    kokoro: SherpaOnnxOfflineTtsKokoroModelConfig,
    kitten: SherpaOnnxOfflineTtsKittenModelConfig,
    zipvoice: SherpaOnnxOfflineTtsZipvoiceModelConfig,
    pocket: SherpaOnnxOfflineTtsPocketModelConfig,
    supertonic: SherpaOnnxOfflineTtsSupertonicModelConfig,
}

#[repr(C)]
struct SherpaOnnxOfflineTtsConfig {
    model: SherpaOnnxOfflineTtsModelConfig,
    rule_fsts: *const c_char,
    max_num_sentences: i32,
    rule_fars: *const c_char,
    silence_scale: f32,
}

#[repr(C)]
struct SherpaOnnxGeneratedAudio {
    samples: *const f32,
    n: i32,
    sample_rate: i32,
}

#[repr(C)]
struct SherpaOnnxGenerationConfig {
    silence_scale: f32,
    speed: f32,
    sid: i32,
    reference_audio: *const f32,
    reference_audio_len: i32,
    reference_sample_rate: i32,
    reference_text: *const c_char,
    num_steps: i32,
    extra: *const c_char,
    phoneme_codepoints: *const i32,
    phoneme_codepoints_lens: *const i32,
    phoneme_codepoints_num_sentences: i32,
    tokens: *const *const c_char,
    tokens_lens: *const i32,
    tokens_num_sentences: i32,
}

type FnGetVersionStr = unsafe extern "C" fn() -> *const c_char;
type FnCreateOfflineTts = unsafe extern "C" fn(*const SherpaOnnxOfflineTtsConfig) -> *const c_void;
type FnDestroyOfflineTts = unsafe extern "C" fn(*const c_void);
type FnOfflineTtsGenerate =
    unsafe extern "C" fn(*const c_void, *const c_char, i32, f32) -> *const SherpaOnnxGeneratedAudio;
type FnOfflineTtsGenerateWithConfig = unsafe extern "C" fn(
    *const c_void,
    *const c_char,
    *const SherpaOnnxGenerationConfig,
    *const c_void,
    *const c_void,
) -> *const SherpaOnnxGeneratedAudio;
type FnDestroyGeneratedAudio = unsafe extern "C" fn(*const SherpaOnnxGeneratedAudio);

struct SherpaApi {
    _module: HMODULE,
    dll_path: PathBuf,
    version: String,
    create_tts: FnCreateOfflineTts,
    destroy_tts: FnDestroyOfflineTts,
    generate: FnOfflineTtsGenerate,
    generate_with_config: Option<FnOfflineTtsGenerateWithConfig>,
    destroy_audio: FnDestroyGeneratedAudio,
}

unsafe impl Send for SherpaApi {}
unsafe impl Sync for SherpaApi {}

struct CachedTtsEngine {
    ptr: *const c_void,
}

unsafe impl Send for CachedTtsEngine {}

impl Drop for CachedTtsEngine {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            if let Ok(api) = get_sherpa_api() {
                unsafe { (api.destroy_tts)(self.ptr) };
            }
            self.ptr = std::ptr::null();
        }
    }
}

static SHERPA_API: OnceLock<Result<SherpaApi, String>> = OnceLock::new();
static ENGINE_CACHE: OnceLock<Mutex<HashMap<String, CachedTtsEngine>>> = OnceLock::new();
static CUSTOM_SCAN_DIR: OnceLock<Mutex<String>> = OnceLock::new();
static LAST_DISCOVERED: OnceLock<Mutex<Vec<LocalTtsModel>>> = OnceLock::new();

pub fn set_custom_tts_dir(dir: &str) {
    let cell = CUSTOM_SCAN_DIR.get_or_init(|| Mutex::new(String::new()));
    if let Ok(mut g) = cell.lock() {
        *g = dir.trim().to_string();
    }
}

fn custom_tts_dir() -> String {
    CUSTOM_SCAN_DIR
        .get_or_init(|| Mutex::new(String::new()))
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub fn find_sherpa_dll() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let a = PathBuf::from(&appdata);
        candidates.push(a.join(r"SelaBar\voice\sherpa-onnx-c-api.dll"));
        candidates.push(a.join(r"SelaBar\sherpa-onnx-c-api.dll"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let l = PathBuf::from(&local);
        candidates.push(l.join(r"Programs\OpenBot\resources\voice\runtime\sherpa-onnx-c-api.dll"));
        candidates.push(l.join(r"SelaBar\voice\sherpa-onnx-c-api.dll"));
        candidates.push(l.join(r"SelaBar\sherpa-onnx-c-api.dll"));
        candidates.push(l.join(r"sherpa-onnx\sherpa-onnx-c-api.dll"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("sherpa-onnx-c-api.dll"));
            candidates.push(parent.join(r"voice\sherpa-onnx-c-api.dll"));
        }
    }
    if let Some(pv) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&pv) {
            candidates.push(dir.join("sherpa-onnx-c-api.dll"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub fn find_piper_exe() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let a = PathBuf::from(&appdata);
        candidates.push(a.join(r"SelaBar\piper\piper.exe"));
        candidates.push(a.join(r"SelaBar\voice\piper.exe"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let l = PathBuf::from(&local);
        candidates.push(l.join(r"piper\piper.exe"));
        candidates.push(l.join(r"Programs\piper\piper.exe"));
    }
    if let Some(pv) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&pv) {
            candidates.push(dir.join("piper.exe"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn get_sherpa_api() -> Result<&'static SherpaApi, String> {
    let res = SHERPA_API.get_or_init(|| {
        let dll = find_sherpa_dll()
            .ok_or_else(|| "sherpa-onnx-c-api.dll not found on this PC".to_string())?;
        let wide: Vec<u16> = dll
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let module = unsafe {
            LoadLibraryExW(
                PCWSTR(wide.as_ptr()),
                None,
                LOAD_LIBRARY_FLAGS(LOAD_WITH_ALTERED_SEARCH_PATH.0),
            )
        }
        .map_err(|e| format!("LoadLibraryExW({}) failed: {}", dll.display(), e))?;

        unsafe fn resolve<T>(m: HMODULE, name: &[u8]) -> Result<T, String> {
            let sym = GetProcAddress(m, PCSTR(name.as_ptr()))
                .ok_or_else(|| format!("Missing symbol {}", String::from_utf8_lossy(name)))?;
            Ok(std::mem::transmute_copy(&sym))
        }

        unsafe {
            let ver_fn: Option<FnGetVersionStr> = GetProcAddress(
                module,
                PCSTR(b"SherpaOnnxGetVersionStr\0".as_ptr()),
            )
            .map(|s| std::mem::transmute_copy(&s));
            let version = ver_fn
                .map(|f| {
                    let p = f();
                    if p.is_null() {
                        String::new()
                    } else {
                        CStr::from_ptr(p).to_string_lossy().into_owned()
                    }
                })
                .unwrap_or_default();

            let create_tts: FnCreateOfflineTts =
                resolve(module, b"SherpaOnnxCreateOfflineTts\0")?;
            let destroy_tts: FnDestroyOfflineTts =
                resolve(module, b"SherpaOnnxDestroyOfflineTts\0")?;
            let generate: FnOfflineTtsGenerate =
                resolve(module, b"SherpaOnnxOfflineTtsGenerate\0")?;
            let generate_with_config: Option<FnOfflineTtsGenerateWithConfig> = GetProcAddress(
                module,
                PCSTR(b"SherpaOnnxOfflineTtsGenerateWithConfig\0".as_ptr()),
            )
            .map(|s| std::mem::transmute_copy(&s));
            let destroy_audio: FnDestroyGeneratedAudio =
                resolve(module, b"SherpaOnnxDestroyOfflineTtsGeneratedAudio\0")?;

            Ok(SherpaApi {
                _module: module,
                dll_path: dll,
                version,
                create_tts,
                destroy_tts,
                generate,
                generate_with_config,
                destroy_audio,
            })
        }
    });
    res.as_ref().map_err(|e| e.clone())
}

fn default_scan_roots() -> Vec<(PathBuf, &'static str)> {
    let mut roots = Vec::new();
    let custom = custom_tts_dir();
    if !custom.is_empty() {
        roots.push((PathBuf::from(custom), "Custom"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let a = PathBuf::from(&appdata);
        roots.push((a.join(r"OpenBot\runtimes"), "OpenBot"));
        roots.push((a.join(r"SelaBar\tts"), "SelaBar"));
        roots.push((a.join(r"SelaBar\models"), "SelaBar"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let l = PathBuf::from(&local);
        roots.push((l.join("sherpa-onnx"), "Local"));
        roots.push((l.join("kokoro"), "Local"));
        roots.push((l.join("piper"), "Local"));
        roots.push((l.join(r"Programs\OpenBot\resources\voice\models"), "OpenBot"));
    }
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let h = PathBuf::from(home);
        roots.push((h.join(r".cache\sherpa-onnx"), "Cache"));
        roots.push((h.join(r".cache\kokoro"), "Cache"));
        roots.push((h.join(r".cache\supertonic"), "Cache"));
        roots.push((h.join(r".local\share\piper"), "Cache"));
    }
    roots
}

fn collect_dirs_up_to_depth(root: &Path, max_depth: usize, out: &mut Vec<PathBuf>) {
    if !root.is_dir() {
        return;
    }
    out.push(root.to_path_buf());
    if max_depth == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(root) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            collect_dirs_up_to_depth(&p, max_depth - 1, out);
        }
    }
}

fn find_matching_file(dir: &Path, pred: impl Fn(&str) -> bool) -> Option<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return None;
    };
    let mut matches: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| pred(&n.to_ascii_lowercase()))
        })
        .collect();
    matches.sort();
    matches.into_iter().next()
}

fn infer_language_from_folder(dir_name: &str, kind: LocalTtsKind) -> String {
    let low = dir_name.to_ascii_lowercase();
    if low.contains("id_id") || low.contains("id-id") || low.contains("indo") {
        return "id-ID".to_string();
    }
    if kind == LocalTtsKind::Supertonic {
        return "multilingual".to_string();
    }
    if low.contains("en-gb") || low.contains("en_gb") {
        return "en-GB".to_string();
    }
    if low.contains("zh") {
        return "zh-CN".to_string();
    }
    if low.contains("ja") {
        return "ja-JP".to_string();
    }
    "en-US".to_string()
}

fn prettify_folder_name(dir: &Path, kind: LocalTtsKind, source_hint: &str) -> String {
    let raw = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Model")
        .trim();
    let lower = raw.to_ascii_lowercase();
    let base = if kind == LocalTtsKind::Supertonic {
        if lower.contains("supertonic-3") || lower.contains("supertonic3") {
            "Supertonic 3".to_string()
        } else if lower.contains("supertonic-2") {
            "Supertonic 2".to_string()
        } else {
            "Supertonic".to_string()
        }
    } else if kind == LocalTtsKind::Kokoro {
        if lower.contains("v1") {
            "Kokoro v1.0".to_string()
        } else {
            "Kokoro".to_string()
        }
    } else {
        raw.replace(['_', '-'], " ")
    };
    if source_hint.is_empty() {
        format!("{} (Local)", base)
    } else {
        format!("{} ({})", base, source_hint)
    }
}

fn sanitize_id_part(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

fn detect_model_in_dir(
    dir: &Path,
    source_hint: &str,
    has_piper: bool,
) -> Option<LocalTtsModel> {
    let dir_name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("model")
        .to_string();
    let dir_low = dir_name.to_ascii_lowercase();

    // 1. Supertonic
    if let (Some(dp), Some(te), Some(ve), Some(voc), Some(tts_json), Some(uidx)) = (
        find_matching_file(dir, |n| n.starts_with("duration_predictor") && n.ends_with(".onnx")),
        find_matching_file(dir, |n| n.starts_with("text_encoder") && n.ends_with(".onnx")),
        find_matching_file(dir, |n| n.starts_with("vector_estimator") && n.ends_with(".onnx")),
        find_matching_file(dir, |n| n.starts_with("vocoder") && n.ends_with(".onnx")),
        find_matching_file(dir, |n| n == "tts.json"),
        find_matching_file(dir, |n| n == "unicode_indexer.bin"),
    ) {
        let style = find_matching_file(dir, |n| n == "voice.bin")
            .or_else(|| find_matching_file(dir, |n| n.ends_with(".bin") && n != "unicode_indexer.bin"));
        if let Some(voice_style) = style {
            let kind = LocalTtsKind::Supertonic;
            let slug = sanitize_id_part(&dir_name);
            return Some(LocalTtsModel {
                id: format!("local:{}:{}", kind.tag(), slug),
                name: prettify_folder_name(dir, kind, source_hint),
                language: infer_language_from_folder(&dir_name, kind),
                kind,
                dir: dir.to_path_buf(),
                source_hint: source_hint.to_string(),
                model: ve.clone(),
                vocoder: Some(voc),
                voices: None,
                tokens: None,
                lexicon: None,
                data_dir: None,
                duration_predictor: Some(dp),
                text_encoder: Some(te),
                vector_estimator: Some(ve),
                tts_json: Some(tts_json),
                unicode_indexer: Some(uidx),
                voice_style: Some(voice_style),
            });
        }
    }

    let tokens = find_matching_file(dir, |n| n == "tokens.txt");
    let data_dir = {
        let p = dir.join("espeak-ng-data");
        if p.is_dir() {
            Some(p)
        } else {
            None
        }
    };
    let lexicon = find_matching_file(dir, |n| n == "lexicon.txt" || n.starts_with("lexicon-"));

    // 2. Kokoro
    if dir_low.contains("kokoro")
        || find_matching_file(dir, |n| n.starts_with("kokoro") && n.ends_with(".onnx")).is_some()
    {
        if let (Some(model), Some(voices), Some(tok)) = (
            find_matching_file(dir, |n| n.ends_with(".onnx")),
            find_matching_file(dir, |n| n == "voices.bin"),
            tokens.clone(),
        ) {
            let kind = LocalTtsKind::Kokoro;
            let slug = sanitize_id_part(&dir_name);
            return Some(LocalTtsModel {
                id: format!("local:{}:{}", kind.tag(), slug),
                name: prettify_folder_name(dir, kind, source_hint),
                language: infer_language_from_folder(&dir_name, kind),
                kind,
                dir: dir.to_path_buf(),
                source_hint: source_hint.to_string(),
                model,
                vocoder: None,
                voices: Some(voices),
                tokens: Some(tok),
                lexicon,
                data_dir,
                duration_predictor: None,
                text_encoder: None,
                vector_estimator: None,
                tts_json: None,
                unicode_indexer: None,
                voice_style: None,
            });
        }
    }

    // 3. Kitten
    if dir_low.contains("kitten") {
        if let (Some(model), Some(voices), Some(tok)) = (
            find_matching_file(dir, |n| n.ends_with(".onnx")),
            find_matching_file(dir, |n| n == "voices.bin"),
            tokens.clone(),
        ) {
            let kind = LocalTtsKind::Kitten;
            let slug = sanitize_id_part(&dir_name);
            return Some(LocalTtsModel {
                id: format!("local:{}:{}", kind.tag(), slug),
                name: prettify_folder_name(dir, kind, source_hint),
                language: infer_language_from_folder(&dir_name, kind),
                kind,
                dir: dir.to_path_buf(),
                source_hint: source_hint.to_string(),
                model,
                vocoder: None,
                voices: Some(voices),
                tokens: Some(tok),
                lexicon: None,
                data_dir,
                duration_predictor: None,
                text_encoder: None,
                vector_estimator: None,
                tts_json: None,
                unicode_indexer: None,
                voice_style: None,
            });
        }
    }

    // 4. Matcha
    if let (Some(acoustic), Some(voc), Some(tok)) = (
        find_matching_file(dir, |n| {
            n.ends_with(".onnx") && (n.starts_with("acoustic") || n.starts_with("model"))
        }),
        find_matching_file(dir, |n| n.ends_with(".onnx") && n.contains("vocos") || n.starts_with("vocoder")),
        tokens.clone(),
    ) {
        let kind = LocalTtsKind::Matcha;
        let slug = sanitize_id_part(&dir_name);
        return Some(LocalTtsModel {
            id: format!("local:{}:{}", kind.tag(), slug),
            name: prettify_folder_name(dir, kind, source_hint),
            language: infer_language_from_folder(&dir_name, kind),
            kind,
            dir: dir.to_path_buf(),
            source_hint: source_hint.to_string(),
            model: acoustic,
            vocoder: Some(voc),
            voices: None,
            tokens: Some(tok),
            lexicon,
            data_dir,
            duration_predictor: None,
            text_encoder: None,
            vector_estimator: None,
            tts_json: None,
            unicode_indexer: None,
            voice_style: None,
        });
    }

    // 5. VITS (sherpa-onnx format: single .onnx + tokens.txt, excluding ASR encoders like parakeet/whisper)
    let looks_like_asr = dir_low.contains("parakeet")
        || dir_low.contains("whisper")
        || dir_low.contains("asr")
        || dir_low.contains("vad")
        || find_matching_file(dir, |n| n.starts_with("encoder") && n.ends_with(".onnx")).is_some()
            && find_matching_file(dir, |n| n.starts_with("joiner") && n.ends_with(".onnx")).is_some();

    if !looks_like_asr {
        if let (Some(tok), Some(onnx)) = (
            tokens,
            find_matching_file(dir, |n| n.ends_with(".onnx") && !n.starts_with("silero")),
        ) {
            let kind = LocalTtsKind::Vits;
            let slug = sanitize_id_part(&dir_name);
            return Some(LocalTtsModel {
                id: format!("local:{}:{}", kind.tag(), slug),
                name: prettify_folder_name(dir, kind, source_hint),
                language: infer_language_from_folder(&dir_name, kind),
                kind,
                dir: dir.to_path_buf(),
                source_hint: source_hint.to_string(),
                model: onnx,
                vocoder: None,
                voices: None,
                tokens: Some(tok),
                lexicon,
                data_dir,
                duration_predictor: None,
                text_encoder: None,
                vector_estimator: None,
                tts_json: None,
                unicode_indexer: None,
                voice_style: None,
            });
        }
    }

    // 6. Piper CLI (`*.onnx` + matching `*.onnx.json`) when piper.exe exists
    if has_piper && !looks_like_asr {
        if let Some(onnx) = find_matching_file(dir, |n| {
            n.ends_with(".onnx") && !n.starts_with("silero") && dir.join(format!("{}.json", n)).is_file()
        }) {
            let kind = LocalTtsKind::PiperCli;
            let fname = onnx
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&dir_name);
            let slug = sanitize_id_part(fname);
            return Some(LocalTtsModel {
                id: format!("local:{}:{}", kind.tag(), slug),
                name: format!("Piper {} ({})", fname.replace(['_', '-'], " "), source_hint),
                language: infer_language_from_folder(fname, kind),
                kind,
                dir: dir.to_path_buf(),
                source_hint: source_hint.to_string(),
                model: onnx,
                vocoder: None,
                voices: None,
                tokens: None,
                lexicon: None,
                data_dir: None,
                duration_predictor: None,
                text_encoder: None,
                vector_estimator: None,
                tts_json: None,
                unicode_indexer: None,
                voice_style: None,
            });
        }
    }

    None
}

pub fn discover_models_in_roots(roots: &[(PathBuf, &str)], has_piper: bool) -> Vec<LocalTtsModel> {
    let mut seen_dirs = HashSet::new();
    let mut seen_ids = HashSet::new();
    let mut out = Vec::new();

    for (root, hint) in roots {
        let mut dirs = Vec::new();
        collect_dirs_up_to_depth(root, 3, &mut dirs);
        for d in dirs {
            let canon = std::fs::canonicalize(&d).unwrap_or(d);
            if !seen_dirs.insert(canon.clone()) {
                continue;
            }
            if let Some(m) = detect_model_in_dir(&canon, hint, has_piper) {
                if seen_ids.insert(m.id.clone()) {
                    out.push(m);
                }
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn discover_local_tts_models() -> Vec<LocalTtsModel> {
    let has_sherpa = find_sherpa_dll().is_some();
    let has_piper = find_piper_exe().is_some();
    if !has_sherpa && !has_piper {
        let empty: Vec<LocalTtsModel> = Vec::new();
        if let Ok(mut g) = LAST_DISCOVERED.get_or_init(|| Mutex::new(Vec::new())).lock() {
            *g = empty.clone();
        }
        return empty;
    }
    let roots = default_scan_roots();
    let mut models = discover_models_in_roots(&roots, has_piper);
    if !has_sherpa {
        models.retain(|m| m.kind == LocalTtsKind::PiperCli);
    }
    if let Ok(mut g) = LAST_DISCOVERED.get_or_init(|| Mutex::new(Vec::new())).lock() {
        *g = models.clone();
    }
    models
}

pub fn cached_local_tts_models() -> Vec<LocalTtsModel> {
    LAST_DISCOVERED
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub fn sherpa_runtime_status() -> Option<PathBuf> {
    find_sherpa_dll()
}

fn cstr_from_path(p: &Path, arena: &mut Vec<CString>) -> *const c_char {
    let s = p.to_string_lossy();
    let cs = CString::new(s.as_bytes()).unwrap_or_else(|_| CString::new("").unwrap());
    arena.push(cs);
    arena.last().unwrap().as_ptr()
}

fn cstr_from_opt_path(p: &Option<PathBuf>, arena: &mut Vec<CString>, empty: *const c_char) -> *const c_char {
    match p {
        Some(path) => cstr_from_path(path, arena),
        None => empty,
    }
}

fn create_sherpa_engine(api: &SherpaApi, model: &LocalTtsModel) -> Result<*const c_void, String> {
    let mut arena: Vec<CString> = Vec::with_capacity(24);
    let empty_cs = CString::new("").unwrap();
    let empty = empty_cs.as_ptr();
    let provider_cs = CString::new("cpu").unwrap();
    let lang_cs = CString::new(if model.language == "en-GB" {
        "b"
    } else {
        "a"
    })
    .unwrap();

    let mut cfg = SherpaOnnxOfflineTtsConfig {
        model: SherpaOnnxOfflineTtsModelConfig {
            vits: SherpaOnnxOfflineTtsVitsModelConfig {
                model: empty,
                lexicon: empty,
                tokens: empty,
                data_dir: empty,
                noise_scale: 0.667,
                noise_scale_w: 0.8,
                length_scale: 1.0,
                dict_dir: empty,
            },
            num_threads: 2,
            debug: 0,
            provider: provider_cs.as_ptr(),
            matcha: SherpaOnnxOfflineTtsMatchaModelConfig {
                acoustic_model: empty,
                vocoder: empty,
                lexicon: empty,
                tokens: empty,
                data_dir: empty,
                noise_scale: 0.667,
                length_scale: 1.0,
                dict_dir: empty,
            },
            kokoro: SherpaOnnxOfflineTtsKokoroModelConfig {
                model: empty,
                voices: empty,
                tokens: empty,
                data_dir: empty,
                length_scale: 1.0,
                dict_dir: empty,
                lexicon: empty,
                lang: empty,
            },
            kitten: SherpaOnnxOfflineTtsKittenModelConfig {
                model: empty,
                voices: empty,
                tokens: empty,
                data_dir: empty,
                length_scale: 1.0,
                lexicon: empty,
            },
            zipvoice: SherpaOnnxOfflineTtsZipvoiceModelConfig {
                tokens: empty,
                encoder: empty,
                decoder: empty,
                vocoder: empty,
                data_dir: empty,
                lexicon: empty,
                feat_scale: 0.1,
                t_shift: 0.5,
                target_rms: 0.1,
                guidance_scale: 1.0,
            },
            pocket: SherpaOnnxOfflineTtsPocketModelConfig {
                lm_flow: empty,
                lm_main: empty,
                encoder: empty,
                decoder: empty,
                text_conditioner: empty,
                vocab_json: empty,
                token_scores_json: empty,
                voice_embedding_cache_capacity: 8,
            },
            supertonic: SherpaOnnxOfflineTtsSupertonicModelConfig {
                duration_predictor: empty,
                text_encoder: empty,
                vector_estimator: empty,
                vocoder: empty,
                tts_json: empty,
                unicode_indexer: empty,
                voice_style: empty,
            },
        },
        rule_fsts: empty,
        max_num_sentences: 1,
        rule_fars: empty,
        silence_scale: 0.2,
    };

    match model.kind {
        LocalTtsKind::Supertonic => {
            cfg.model.supertonic.duration_predictor =
                cstr_from_opt_path(&model.duration_predictor, &mut arena, empty);
            cfg.model.supertonic.text_encoder =
                cstr_from_opt_path(&model.text_encoder, &mut arena, empty);
            cfg.model.supertonic.vector_estimator =
                cstr_from_opt_path(&model.vector_estimator, &mut arena, empty);
            cfg.model.supertonic.vocoder =
                cstr_from_opt_path(&model.vocoder, &mut arena, empty);
            cfg.model.supertonic.tts_json =
                cstr_from_opt_path(&model.tts_json, &mut arena, empty);
            cfg.model.supertonic.unicode_indexer =
                cstr_from_opt_path(&model.unicode_indexer, &mut arena, empty);
            cfg.model.supertonic.voice_style =
                cstr_from_opt_path(&model.voice_style, &mut arena, empty);
        }
        LocalTtsKind::Kokoro => {
            cfg.model.kokoro.model = cstr_from_path(&model.model, &mut arena);
            cfg.model.kokoro.voices = cstr_from_opt_path(&model.voices, &mut arena, empty);
            cfg.model.kokoro.tokens = cstr_from_opt_path(&model.tokens, &mut arena, empty);
            cfg.model.kokoro.data_dir = cstr_from_opt_path(&model.data_dir, &mut arena, empty);
            cfg.model.kokoro.lexicon = cstr_from_opt_path(&model.lexicon, &mut arena, empty);
            cfg.model.kokoro.lang = lang_cs.as_ptr();
        }
        LocalTtsKind::Kitten => {
            cfg.model.kitten.model = cstr_from_path(&model.model, &mut arena);
            cfg.model.kitten.voices = cstr_from_opt_path(&model.voices, &mut arena, empty);
            cfg.model.kitten.tokens = cstr_from_opt_path(&model.tokens, &mut arena, empty);
            cfg.model.kitten.data_dir = cstr_from_opt_path(&model.data_dir, &mut arena, empty);
        }
        LocalTtsKind::Matcha => {
            cfg.model.matcha.acoustic_model = cstr_from_path(&model.model, &mut arena);
            cfg.model.matcha.vocoder = cstr_from_opt_path(&model.vocoder, &mut arena, empty);
            cfg.model.matcha.tokens = cstr_from_opt_path(&model.tokens, &mut arena, empty);
            cfg.model.matcha.lexicon = cstr_from_opt_path(&model.lexicon, &mut arena, empty);
            cfg.model.matcha.data_dir = cstr_from_opt_path(&model.data_dir, &mut arena, empty);
        }
        LocalTtsKind::Vits => {
            cfg.model.vits.model = cstr_from_path(&model.model, &mut arena);
            cfg.model.vits.tokens = cstr_from_opt_path(&model.tokens, &mut arena, empty);
            cfg.model.vits.lexicon = cstr_from_opt_path(&model.lexicon, &mut arena, empty);
            cfg.model.vits.data_dir = cstr_from_opt_path(&model.data_dir, &mut arena, empty);
        }
        LocalTtsKind::PiperCli => {
            return Err("PiperCli uses external executable".to_string());
        }
    }

    let ptr = unsafe { (api.create_tts)(&cfg) };
    // Explicitly keep all CStrings alive until create_tts has finished copying paths.
    drop(arena);
    drop(lang_cs);
    drop(provider_cs);
    drop(empty_cs);

    if ptr.is_null() {
        Err(format!(
            "SherpaOnnxCreateOfflineTts returned null for {} ({}, dll={})",
            model.name,
            api.version,
            api.dll_path.display()
        ))
    } else {
        Ok(ptr)
    }
}

fn synthesize_piper_cli(model: &LocalTtsModel, text: &str) -> Result<(Vec<f64>, u32), String> {
    let piper = find_piper_exe().ok_or_else(|| "piper.exe not found".to_string())?;
    let mut child = Command::new(&piper)
        .args(["--model", &model.model.to_string_lossy(), "--output-raw"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("piper.exe spawn failed: {}", e))?;

    if let Some(mut sin) = child.stdin.take() {
        use std::io::Write;
        let _ = sin.write_all(text.as_bytes());
        let _ = sin.write_all(b"\n");
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("piper.exe wait failed: {}", e))?;
    if !out.status.success() || out.stdout.len() < 4 {
        return Err(format!(
            "piper.exe failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let sr = std::fs::read_to_string(format!("{}.json", model.model.to_string_lossy()))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.pointer("/audio/sample_rate").and_then(|x| x.as_u64()))
        .unwrap_or(22050) as u32;
    let samples: Vec<f64> = out
        .stdout
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]) as f64 / 32768.0)
        .collect();
    if samples.is_empty() {
        return Err("piper.exe produced empty audio".to_string());
    }
    Ok((samples, sr))
}

pub fn synthesize_local_pcm(
    model_id: &str,
    text: &str,
    speaker_id: i32,
    speed: f32,
) -> Result<(Vec<f64>, u32), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("empty local TTS input".to_string());
    }

    let models = {
        let cached = cached_local_tts_models();
        if cached.iter().any(|m| m.id == model_id) {
            cached
        } else {
            discover_local_tts_models()
        }
    };
    let model = models
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| format!("Local TTS model '{}' not found", model_id))?;

    if model.kind == LocalTtsKind::PiperCli {
        return synthesize_piper_cli(&model, trimmed);
    }

    let api = get_sherpa_api()?;
    let cache = ENGINE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().map_err(|_| "local TTS mutex poisoned")?;
    if !guard.contains_key(&model.id) {
        let ptr = create_sherpa_engine(api, &model)?;
        guard.insert(model.id.clone(), CachedTtsEngine { ptr });
    }
    let engine_ptr = guard.get(&model.id).unwrap().ptr;

    let text_cs =
        CString::new(trimmed.as_bytes()).map_err(|e| format!("CString error: {}", e))?;
    let extra_cs = CString::new(r#"{"lang":"en"}"#).unwrap();

    let audio_ptr = unsafe {
        if model.kind == LocalTtsKind::Supertonic {
            if let Some(gen_cfg_fn) = api.generate_with_config {
                let gcfg = SherpaOnnxGenerationConfig {
                    silence_scale: 0.2,
                    speed: speed.clamp(0.5, 2.0),
                    sid: speaker_id.max(0),
                    reference_audio: std::ptr::null(),
                    reference_audio_len: 0,
                    reference_sample_rate: 0,
                    reference_text: std::ptr::null(),
                    num_steps: 5,
                    extra: extra_cs.as_ptr(),
                    phoneme_codepoints: std::ptr::null(),
                    phoneme_codepoints_lens: std::ptr::null(),
                    phoneme_codepoints_num_sentences: 0,
                    tokens: std::ptr::null(),
                    tokens_lens: std::ptr::null(),
                    tokens_num_sentences: 0,
                };
                gen_cfg_fn(
                    engine_ptr,
                    text_cs.as_ptr(),
                    &gcfg,
                    std::ptr::null(),
                    std::ptr::null(),
                )
            } else {
                (api.generate)(engine_ptr, text_cs.as_ptr(), speaker_id.max(0), speed.clamp(0.5, 2.0))
            }
        } else {
            (api.generate)(engine_ptr, text_cs.as_ptr(), speaker_id.max(0), speed.clamp(0.5, 2.0))
        }
    };

    if audio_ptr.is_null() {
        return Err(format!("Local TTS synthesis returned null for {}", model.name));
    }

    let (samples, sr) = unsafe {
        let a = &*audio_ptr;
        let len = a.n.max(0) as usize;
        let sr = a.sample_rate.max(8000) as u32;
        let out = if a.samples.is_null() || len == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(a.samples, len)
                .iter()
                .map(|&v| v as f64)
                .collect()
        };
        (api.destroy_audio)(audio_ptr);
        (out, sr)
    };

    if samples.is_empty() {
        return Err(format!("Local TTS synthesized zero samples for {}", model.name));
    }
    Ok((samples, sr))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn discovers_supertonic_and_kokoro_and_skips_asr() {
        let base = std::env::temp_dir().join(format!(
            "selabar_local_tts_test_{}",
            crate::state::now_unix_ms()
        ));
        let sup = base.join("supertonic-3-int8");
        let kok = base.join("kokoro-en-v0_19");
        let asr = base.join("parakeet-tdt-0.6b-v3-int8");
        fs::create_dir_all(&sup).unwrap();
        fs::create_dir_all(&kok).unwrap();
        fs::create_dir_all(&asr).unwrap();

        for f in [
            "duration_predictor.int8.onnx",
            "text_encoder.int8.onnx",
            "vector_estimator.int8.onnx",
            "vocoder.int8.onnx",
            "tts.json",
            "unicode_indexer.bin",
            "voice.bin",
        ] {
            fs::write(sup.join(f), b"stub").unwrap();
        }
        for f in ["model.onnx", "voices.bin", "tokens.txt"] {
            fs::write(kok.join(f), b"stub").unwrap();
        }
        for f in ["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt"] {
            fs::write(asr.join(f), b"stub").unwrap();
        }

        let found = discover_models_in_roots(&[(base.clone(), "Test")], false);
        let _ = fs::remove_dir_all(&base);

        assert_eq!(found.len(), 2);
        assert!(found
            .iter()
            .any(|m| m.kind == LocalTtsKind::Supertonic && m.id == "local:supertonic:supertonic-3-int8"));
        assert!(found
            .iter()
            .any(|m| m.kind == LocalTtsKind::Kokoro && m.id == "local:kokoro:kokoro-en-v0_19"));
    }

    #[test]
    fn live_openbot_supertonic3_smoke_test_when_installed() {
        let models = discover_local_tts_models();
        if let Some(sup) = models.iter().find(|m| m.kind == LocalTtsKind::Supertonic) {
            if find_sherpa_dll().is_some() {
                let res = synthesize_local_pcm(&sup.id, "Hello SelaBar", 0, 1.0);
                match res {
                    Ok((samples, sr)) => {
                        assert!(!samples.is_empty());
                        assert!(sr >= 16_000);
                        eprintln!(
                            "[smoke] LIVE Supertonic-3 PASS: {} samples @ {} Hz",
                            samples.len(),
                            sr
                        );
                    }
                    Err(e) => panic!("Supertonic-3 live smoke failed: {}", e),
                }
            }
        }
    }
}
