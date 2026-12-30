use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

fn default_true() -> bool {
    true
}
fn default_false() -> bool {
    false
}
fn default_notch_style() -> String {
    "black".to_string()
}
fn default_shell_mode() -> String {
    "notch".to_string()
}
fn default_dock_side() -> String {
    "bottom".to_string()
}
fn default_dock_size() -> String {
    "default".to_string()
}
fn default_notch_size() -> String {
    "default".to_string()
}
fn default_time_format() -> String {
    "24h".to_string()
}
fn default_ui_language() -> String {
    "en".to_string()
}
fn default_tts_voice() -> String {
    "auto".to_string()
}
fn default_companion_sleeps() -> String {
    "auto".to_string()
}
fn default_collapsed_right() -> String {
    "time".to_string()
}
fn default_avatar() -> String {
    "ghost".to_string()
}
fn default_companion_mode() -> String {
    "time".to_string()
}
fn default_focus_minutes() -> i32 {
    25
}
fn default_display_id() -> String {
    "primary".to_string()
}
fn default_router_url() -> String {
    String::new()
}
fn default_ai_primary_provider() -> String {
    "auto".to_string()
}
fn default_hotkey_voice() -> String {
    "Ctrl+Alt+V".to_string()
}
fn default_hotkey_dictate() -> String {
    "Ctrl+Alt+D".to_string()
}
fn default_hotkey_ask() -> String {
    "Ctrl+Alt+C".to_string()
}
fn default_hotkey_chat() -> String {
    "Alt+C".to_string()
}
fn default_hotkey_screen_ai() -> String {
    "Ctrl+Alt+Z".to_string()
}
fn default_ai_access_mode() -> String {
    "auto".to_string()
}
fn default_mic_noise_suppression() -> String {
    "auto".to_string()
}
fn default_openbot_url() -> String {
    "http://127.0.0.1:4800".to_string()
}
fn default_bridge_port() -> u16 {
    19480
}
fn default_gcal_calendar_id() -> String {
    "primary".to_string()
}
fn default_ai_control_mode() -> String {
    "adaptive".to_string()
}
fn default_live_voice_engine() -> String {
    "local".to_string()
}
fn default_realtime_provider() -> String {
    "gemini".to_string()
}
fn default_realtime_model() -> String {
    "gemini-2.5-flash-native-audio-preview-12-2025".to_string()
}
fn default_realtime_voice_name() -> String {
    "Aoede".to_string()
}
fn default_dexter_server_url() -> String {
    "ws://127.0.0.1:8765/ws".to_string()
}
fn default_teleprompter_script() -> String {
    "Halo semuanya! Selamat datang di sesi hari ini.\n\nIni adalah Teleprompter SelaBar yang berada tepat di bawah kamera, sehingga kontak mata tetap natural menghadap audiens.\n\nAtur kecepatan gulir lewat pil di bawah, atau aktifkan Mode Suara agar teks berjalan otomatis saat Anda berbicara dan berhenti saat Anda diam.\n\nKlik Edit untuk menempel atau menulis naskah Anda sendiri.".to_string()
}
fn default_teleprompter_speed() -> f32 {
    40.0
}
fn default_teleprompter_font_size() -> f32 {
    20.0
}

fn de_i32_from_num<'de, D>(deserializer: D) -> Result<i32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = Value::deserialize(deserializer)?;
    let n = match val {
        Value::Number(num) => num
            .as_i64()
            .map(|v| v as f64)
            .or_else(|| num.as_f64())
            .unwrap_or(25.0),
        Value::String(s) => s.trim().parse::<f64>().unwrap_or(25.0),
        _ => 25.0,
    };
    if !n.is_finite() || n <= 0.0 {
        return Ok(25);
    }
    Ok(n.round().max(1.0) as i32)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default = "default_true")]
    pub show_music: bool,
    #[serde(default = "default_true")]
    pub lyrics_on_closed: bool,
    #[serde(default = "default_false")]
    pub show_tasks: bool,
    #[serde(default = "default_true")]
    pub show_avatar: bool,
    #[serde(default = "default_false")]
    pub show_focus: bool,
    #[serde(default = "default_true")]
    pub show_ai_usage: bool,
    #[serde(default = "default_false")]
    pub show_status: bool,
    #[serde(default = "default_true")]
    pub show_weather: bool,
    #[serde(default)]
    pub weather_location: String,
    #[serde(default)]
    pub weather_saved_cities: Vec<String>,
    #[serde(default = "default_true")]
    pub two_finger_swipe: bool,
    #[serde(default = "default_true")]
    pub ambient_video: bool,
    #[serde(default = "default_true")]
    pub album_tint: bool,
    #[serde(default = "default_true")]
    pub start_on_boot: bool,
    #[serde(default = "default_notch_style")]
    pub notch_style: String,
    #[serde(default = "default_shell_mode")]
    pub shell_mode: String,
    #[serde(default = "default_dock_side")]
    pub dock_side: String,
    #[serde(default = "default_dock_size")]
    pub dock_size: String,
    #[serde(default = "default_notch_size")]
    pub notch_size: String,
    #[serde(default = "default_time_format")]
    pub time_format: String,
    #[serde(default = "default_ui_language")]
    pub ui_language: String,
    #[serde(default)]
    pub hidden_views: Vec<String>,
    #[serde(default = "default_collapsed_right")]
    pub collapsed_right: String,
    #[serde(default = "default_true")]
    pub catch_screenshots: bool,
    #[serde(default = "default_avatar")]
    pub avatar: String,
    #[serde(default = "default_companion_mode")]
    pub companion_mode: String,
    #[serde(default = "default_companion_sleeps")]
    pub companion_sleeps: String,
    #[serde(default = "default_focus_minutes", deserialize_with = "de_i32_from_num")]
    pub focus_minutes: i32,
    #[serde(default)]
    pub hidden_limits: Vec<String>,
    #[serde(default = "default_display_id")]
    pub selected_display_id: String,
    #[serde(default = "default_true")]
    pub hide_on_fullscreen: bool,
    #[serde(default = "default_false")]
    pub tuck_for_browsers: bool,
    #[serde(default = "default_false")]
    pub hide_in_screenshots: bool,
    #[serde(default = "default_false")]
    pub dnd: bool,
    #[serde(default = "default_false")]
    pub dn_voice_enabled: bool,
    #[serde(default = "default_tts_voice")]
    pub tts_voice: String,
    #[serde(default = "default_true")]
    pub dn_stt_enabled: bool,
    #[serde(default = "default_true")]
    pub dn_extras_ai: bool,
    #[serde(default = "default_hotkey_voice")]
    pub hotkey_voice: String,
    #[serde(default = "default_hotkey_dictate")]
    pub hotkey_dictate: String,
    #[serde(default = "default_hotkey_ask")]
    pub hotkey_ask: String,
    #[serde(default = "default_hotkey_chat")]
    pub hotkey_chat: String,
    #[serde(default = "default_hotkey_screen_ai")]
    pub hotkey_screen_ai: String,
    #[serde(default = "default_router_url")]
    pub dn_router_base_url: String,
    #[serde(default)]
    pub dn_router_key_sealed: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dn_router_key: String,
    #[serde(default)]
    pub dn_router_model: String,
    #[serde(default)]
    pub dn_router_voice_model: String,
    #[serde(default)]
    pub dn_router_convo_model: String,
    #[serde(default)]
    pub dn_gemini_key_sealed: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dn_gemini_key: String,
    #[serde(default)]
    pub dn_gemini_model: String,
    #[serde(default)]
    pub dn_openai_base_url: String,
    #[serde(default)]
    pub dn_openai_key_sealed: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dn_openai_key: String,
    #[serde(default)]
    pub dn_openai_model: String,
    #[serde(default = "default_ai_primary_provider")]
    pub dn_ai_primary_provider: String,
    #[serde(default = "default_ai_access_mode")]
    pub dn_ai_access_mode: String,
    #[serde(default = "default_mic_noise_suppression")]
    pub mic_noise_suppression: String,
    #[serde(default)]
    pub local_tts_dir: String,
    #[serde(default = "default_false")]
    pub openbot_enabled: bool,
    #[serde(default = "default_openbot_url")]
    pub openbot_url: String,
    #[serde(default)]
    pub openbot_agent_id: String,
    #[serde(default = "default_false")]
    pub openbot_route_chat: bool,
    #[serde(default)]
    pub openbot_token_sealed: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub openbot_token: String,
    #[serde(default)]
    pub ai_workspace_dir: String,
    #[serde(default = "default_false")]
    pub bridge_server_enabled: bool,
    #[serde(default = "default_bridge_port")]
    pub bridge_server_port: u16,
    #[serde(default)]
    pub bridge_secret_sealed: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bridge_secret: String,
    #[serde(default = "default_false")]
    pub gcal_enabled: bool,
    /// Google refused the refresh token, so only a new login can bring the sync back.
    #[serde(default)]
    pub gcal_needs_login: bool,
    /// Record text that looks like a password (hidden and encrypted) instead of skipping it.
    #[serde(default = "default_true")]
    pub clipboard_keep_secrets: bool,
    #[serde(default)]
    pub gcal_client_id: String,
    #[serde(default)]
    pub gcal_client_secret_sealed: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub gcal_client_secret: String,
    #[serde(default)]
    pub gcal_access_token_sealed: String,
    #[serde(default)]
    pub gcal_refresh_token_sealed: String,
    #[serde(default)]
    pub gcal_token_expires_at: i64,
    #[serde(default)]
    pub gcal_account_email: String,
    #[serde(default = "default_gcal_calendar_id")]
    pub gcal_calendar_id: String,
    #[serde(default)]
    pub gcal_last_sync_ms: i64,
    #[serde(default = "default_ai_control_mode")]
    pub ai_control_mode: String,
    #[serde(default = "default_false")]
    pub dive_mode: bool,
    #[serde(default = "default_true")]
    pub ai_screen_stream_enabled: bool,
    #[serde(default = "default_false")]
    pub ai_private_window_mode: bool,
    #[serde(default = "default_true")]
    pub ai_streaming_actions: bool,
    #[serde(default)]
    pub ai_fast_decider_model: String,
    #[serde(default = "default_live_voice_engine")]
    pub live_voice_engine: String,
    #[serde(default = "default_realtime_provider")]
    pub realtime_provider: String,
    #[serde(default = "default_realtime_model")]
    pub realtime_model: String,
    #[serde(default = "default_realtime_voice_name")]
    pub realtime_voice_name: String,
    #[serde(default = "default_true")]
    pub realtime_send_screen: bool,
    #[serde(default = "default_true")]
    pub realtime_barge_in: bool,
    #[serde(default = "default_true")]
    pub realtime_use_router_executor: bool,
    #[serde(default = "default_false")]
    pub dexter_enabled: bool,
    #[serde(default = "default_dexter_server_url")]
    pub dexter_server_url: String,
    #[serde(default)]
    pub dexter_api_key_sealed: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dexter_api_key: String,
    #[serde(default = "default_true")]
    pub dexter_auto_start: bool,
    #[serde(default = "default_teleprompter_script")]
    pub teleprompter_script: String,
    #[serde(default = "default_teleprompter_speed")]
    pub teleprompter_speed: f32,
    #[serde(default = "default_teleprompter_font_size")]
    pub teleprompter_font_size: f32,
    #[serde(default = "default_false")]
    pub teleprompter_voice_mode: bool,
    #[serde(default)]
    pub last_seen_version: String,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            show_music: true,
            lyrics_on_closed: true,
            show_tasks: false,
            show_avatar: true,
            show_focus: false,
            show_ai_usage: true,
            show_status: false,
            show_weather: true,
            weather_location: String::new(),
            weather_saved_cities: Vec::new(),
            two_finger_swipe: true,
            ambient_video: true,
            album_tint: true,
            start_on_boot: true,
            notch_style: default_notch_style(),
            shell_mode: default_shell_mode(),
            dock_side: default_dock_side(),
            dock_size: default_dock_size(),
            notch_size: default_notch_size(),
            time_format: default_time_format(),
            ui_language: default_ui_language(),
            hidden_views: Vec::new(),
            collapsed_right: default_collapsed_right(),
            catch_screenshots: true,
            avatar: default_avatar(),
            companion_mode: default_companion_mode(),
            companion_sleeps: default_companion_sleeps(),
            focus_minutes: default_focus_minutes(),
            hidden_limits: Vec::new(),
            selected_display_id: default_display_id(),
            hide_on_fullscreen: true,
            tuck_for_browsers: false,
            hide_in_screenshots: false,
            dnd: false,
            dn_voice_enabled: false,
            tts_voice: default_tts_voice(),
            dn_stt_enabled: true,
            dn_extras_ai: true,
            hotkey_voice: default_hotkey_voice(),
            hotkey_dictate: default_hotkey_dictate(),
            hotkey_ask: default_hotkey_ask(),
            hotkey_chat: default_hotkey_chat(),
            hotkey_screen_ai: default_hotkey_screen_ai(),
            dn_router_base_url: default_router_url(),
            dn_router_key_sealed: String::new(),
            dn_router_key: String::new(),
            dn_router_model: String::new(),
            dn_router_voice_model: String::new(),
            dn_router_convo_model: String::new(),
            dn_gemini_key_sealed: String::new(),
            dn_gemini_key: String::new(),
            dn_gemini_model: String::new(),
            dn_openai_base_url: String::new(),
            dn_openai_key_sealed: String::new(),
            dn_openai_key: String::new(),
            dn_openai_model: String::new(),
            dn_ai_primary_provider: default_ai_primary_provider(),
            dn_ai_access_mode: default_ai_access_mode(),
            mic_noise_suppression: default_mic_noise_suppression(),
            local_tts_dir: String::new(),
            openbot_enabled: false,
            openbot_url: default_openbot_url(),
            openbot_agent_id: String::new(),
            openbot_route_chat: false,
            openbot_token_sealed: String::new(),
            openbot_token: String::new(),
            ai_workspace_dir: String::new(),
            bridge_server_enabled: false,
            bridge_server_port: default_bridge_port(),
            bridge_secret_sealed: String::new(),
            bridge_secret: String::new(),
            gcal_enabled: false,
            gcal_needs_login: false,
            clipboard_keep_secrets: true,
            gcal_client_id: String::new(),
            gcal_client_secret_sealed: String::new(),
            gcal_client_secret: String::new(),
            gcal_access_token_sealed: String::new(),
            gcal_refresh_token_sealed: String::new(),
            gcal_token_expires_at: 0,
            gcal_account_email: String::new(),
            gcal_calendar_id: default_gcal_calendar_id(),
            gcal_last_sync_ms: 0,
            ai_control_mode: default_ai_control_mode(),
            dive_mode: false,
            ai_screen_stream_enabled: true,
            ai_private_window_mode: false,
            ai_streaming_actions: true,
            ai_fast_decider_model: String::new(),
            live_voice_engine: default_live_voice_engine(),
            realtime_provider: default_realtime_provider(),
            realtime_model: default_realtime_model(),
            realtime_voice_name: default_realtime_voice_name(),
            realtime_send_screen: true,
            realtime_barge_in: true,
            realtime_use_router_executor: true,
            dexter_enabled: false,
            dexter_server_url: default_dexter_server_url(),
            dexter_api_key_sealed: String::new(),
            dexter_api_key: String::new(),
            dexter_auto_start: true,
            teleprompter_script: default_teleprompter_script(),
            teleprompter_speed: default_teleprompter_speed(),
            teleprompter_font_size: default_teleprompter_font_size(),
            teleprompter_voice_mode: false,
            last_seen_version: String::new(),
            extra: HashMap::new(),
        }
    }
}

impl Settings {
    pub fn from_value(v: &Value) -> Self {
        let mut s: Settings = if let Some(obj) = v.as_object() {
            if let Ok(parsed) = serde_json::from_value(v.clone()) {
                parsed
            } else {
                // Field-by-field fallback so one legacy/malformed key never resets all toggles
                let mut cur = serde_json::to_value(Settings::default()).unwrap_or_else(|_| Value::Object(serde_json::Map::new()));
                if let Some(cur_obj) = cur.as_object_mut() {
                    for (k, val) in obj {
                        let fixed = if k == "focusMinutes" {
                            val.as_f64()
                                .map(|f| Value::from(if f.is_finite() && f > 0.0 { f.round().max(1.0) as i32 } else { 25 }))
                                .unwrap_or_else(|| Value::from(25))
                        } else {
                            val.clone()
                        };
                        let probe_key_val = serde_json::json!({ k: fixed });
                        let mut trial_obj = cur_obj.clone();
                        trial_obj.insert(k.clone(), fixed.clone());
                        if serde_json::from_value::<Settings>(Value::Object(trial_obj)).is_ok() {
                            cur_obj.insert(k.clone(), fixed);
                        } else {
                            let _ = probe_key_val;
                        }
                    }
                }
                serde_json::from_value(cur).unwrap_or_default()
            }
        } else {
            Settings::default()
        };
        s.apply_migrations();
        s
    }

    pub fn apply_migrations(&mut self) {
        self.show_focus = false;
        match self.notch_style.as_str() {
            "translucent" => self.notch_style = "glass".to_string(),
            "mica" | "" => self.notch_style = "black".to_string(),
            _ => {}
        }
        match self.companion_mode.as_str() {
            "ai" | "screen" => self.companion_mode = "calendar".to_string(),
            "tasks" | "reminder" => self.companion_mode = "focus".to_string(),
            "" | "false" => self.companion_mode = "time".to_string(),
            _ => {}
        }
        if self.focus_minutes <= 0 {
            self.focus_minutes = 25;
        }
        match self.dn_ai_primary_provider.trim().to_ascii_lowercase().as_str() {
            "router" => self.dn_ai_primary_provider = "router".to_string(),
            "gemini" => self.dn_ai_primary_provider = "gemini".to_string(),
            "openai" => self.dn_ai_primary_provider = "openai".to_string(),
            _ => self.dn_ai_primary_provider = "auto".to_string(),
        }
        match self.mic_noise_suppression.trim().to_ascii_lowercase().as_str() {
            "off" => self.mic_noise_suppression = "off".to_string(),
            "strong" => self.mic_noise_suppression = "strong".to_string(),
            _ => self.mic_noise_suppression = "auto".to_string(),
        }
        if self.openbot_url.trim().is_empty() {
            self.openbot_url = default_openbot_url();
        }
        // Migrate legacy split AGY/Gemini hidden_limits into unified provider ID "agy"
        let had_agy_5h = self.hidden_limits.iter().any(|h| h == "agy_5h");
        let had_agy_wk = self.hidden_limits.iter().any(|h| h == "agy_weekly");
        let had_gem = self.hidden_limits.iter().any(|h| h == "gemini");
        if had_agy_5h || had_agy_wk || had_gem {
            self.hidden_limits
                .retain(|h| h != "agy_5h" && h != "agy_weekly" && h != "gemini");
            if ((had_agy_5h && had_agy_wk) || had_gem)
                && !self.hidden_limits.iter().any(|h| h == "agy")
            {
                self.hidden_limits.push("agy".to_string());
            }
        }
        // Enforce maximum 4 active Home cards so Settings switches always match what renders
        self.enforce_max_home_cards();
        if self.bridge_server_port == 0 {
            self.bridge_server_port = default_bridge_port();
        } else if self.bridge_server_port < 1024 {
            self.bridge_server_port = 1024;
        }
        if self.avatar.is_empty() {
            self.avatar = "ghost".to_string();
        }
        if self.notch_style == "glass" {
            self.hide_in_screenshots = true;
        }
        if self.dn_router_voice_model.trim().eq_ignore_ascii_case("voice") {
            self.dn_router_voice_model.clear();
        }
        if self.dn_router_convo_model.trim().eq_ignore_ascii_case("voice") {
            self.dn_router_convo_model.clear();
        }
        if self.hotkey_voice.trim().is_empty() {
            self.hotkey_voice = default_hotkey_voice();
        }
        if self.hotkey_dictate.trim().is_empty() {
            self.hotkey_dictate = default_hotkey_dictate();
        }
        if self.hotkey_ask.trim().is_empty() {
            self.hotkey_ask = default_hotkey_ask();
        }
        if self.hotkey_chat.trim().is_empty() {
            self.hotkey_chat = default_hotkey_chat();
        }
        if self.hotkey_screen_ai.trim().is_empty() {
            self.hotkey_screen_ai = default_hotkey_screen_ai();
        }
        if self.dn_ai_access_mode.trim().eq_ignore_ascii_case("manual") {
            self.dn_ai_access_mode = "manual".to_string();
        } else {
            self.dn_ai_access_mode = "auto".to_string();
        }
        if !matches!(self.notch_size.as_str(), "small" | "default" | "large") {
            self.notch_size = default_notch_size();
        }
        if self.time_format.trim().eq_ignore_ascii_case("12h") {
            self.time_format = "12h".to_string();
        } else {
            self.time_format = "24h".to_string();
        }
        if self.ui_language.trim().eq_ignore_ascii_case("id") {
            self.ui_language = "id".to_string();
        } else {
            self.ui_language = "en".to_string();
        }
        if self.shell_mode.trim().eq_ignore_ascii_case("island") {
            self.shell_mode = "island".to_string();
        } else {
            self.shell_mode = "notch".to_string();
        }
        if self.companion_sleeps == "time" || self.companion_sleeps.trim().is_empty() {
            self.companion_sleeps = default_companion_sleeps();
        }
        if self.tts_voice.trim().is_empty() {
            self.tts_voice = default_tts_voice();
        }
        let mut dedup_cities: Vec<String> = Vec::with_capacity(self.weather_saved_cities.len().min(8) + 1);
        for c in &self.weather_saved_cities {
            let cleaned = crate::backend::web::clean_city_name(c);
            if !cleaned.is_empty()
                && !dedup_cities.iter().any(|ex| ex.eq_ignore_ascii_case(&cleaned))
            {
                dedup_cities.push(cleaned);
                if dedup_cities.len() >= 8 {
                    break;
                }
            }
        }
        let loc_clean = crate::backend::web::clean_city_name(&self.weather_location);
        if !loc_clean.is_empty()
            && dedup_cities.len() < 8
            && !dedup_cities.iter().any(|ex| ex.eq_ignore_ascii_case(&loc_clean))
        {
            dedup_cities.push(loc_clean);
        }
        if !self.teleprompter_speed.is_finite() || self.teleprompter_speed <= 0.0 {
            self.teleprompter_speed = default_teleprompter_speed();
        } else {
            self.teleprompter_speed = self.teleprompter_speed.clamp(10.0, 160.0);
        }
        if !self.teleprompter_font_size.is_finite() || self.teleprompter_font_size <= 0.0 {
            self.teleprompter_font_size = default_teleprompter_font_size();
        } else {
            self.teleprompter_font_size = self.teleprompter_font_size.clamp(14.0, 32.0);
        }
        self.weather_saved_cities = dedup_cities;
    }

    pub fn active_home_card_count(&self) -> usize {
        [
            self.show_avatar,
            self.show_music,
            self.show_tasks,
            self.show_status,
            self.show_ai_usage,
        ]
        .into_iter()
        .filter(|&on| on)
        .count()
    }

    pub fn enforce_max_home_cards(&mut self) {
        // Matches build_glance_cards priority order: max 4 active cards at once.
        let mut active = 0usize;
        for flag in [
            &mut self.show_avatar,
            &mut self.show_music,
            &mut self.show_tasks,
            &mut self.show_status,
            &mut self.show_ai_usage,
        ] {
            if *flag {
                if active >= 4 {
                    *flag = false;
                } else {
                    active += 1;
                }
            }
        }
    }

    pub fn notch_scale(&self) -> f32 {
        match self.notch_size.as_str() {
            "small" => 0.86,
            "large" => 1.14,
            _ => 1.0,
        }
    }

    pub fn is_24h(&self) -> bool {
        self.time_format != "12h"
    }

    pub fn is_id(&self) -> bool {
        self.ui_language == "id"
    }

    pub fn is_island(&self) -> bool {
        self.shell_mode == "island"
    }

    pub fn accent_hex(&self) -> &'static str {
        if self.avatar == "photo" {
            return "#FFFFFF";
        }
        avatar_hex(&self.avatar)
    }
}

pub fn avatar_hex(id: &str) -> &'static str {
    match id {
        "ghost" => "#F4F2FA",
        "cat" => "#FF8C42",
        "blob" => "#2FCB7A",
        "clover" => "#35B8FF",
        "droid" => "#D5DBEA",
        "alien" => "#9BE85A",
        "cloud" => "#CFE6FF",
        _ => "#F4F2FA",
    }
}

pub fn avatar_rgb(id: &str) -> (u8, u8, u8) {
    hex_to_rgb(avatar_hex(id))
}

pub fn next_avatar_species(cur: &str, has_photo: bool) -> &'static str {
    let mut list: Vec<&'static str> =
        vec!["ghost", "cat", "blob", "clover", "droid", "alien", "cloud"];
    if has_photo {
        list.push("photo");
    }
    if let Some(pos) = list.iter().position(|&s| s == cur) {
        list[(pos + 1) % list.len()]
    } else {
        list[0]
    }
}

pub fn hex_to_rgb(hex: &str) -> (u8, u8, u8) {
    let h = hex.trim().trim_start_matches('#');
    if h.len() == 6 {
        let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(244);
        let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(242);
        let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(250);
        return (r, g, b);
    }
    (244, 242, 250)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TodoItem {
    #[serde(default)]
    pub id: String,
    #[serde(default, alias = "text")]
    pub label: String,
    #[serde(default)]
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReminderItem {
    #[serde(default)]
    pub id: String,
    #[serde(default, alias = "due")]
    pub at: i64,
    #[serde(default, alias = "text")]
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEvent {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub end_time: String,
    #[serde(default)]
    pub end_at: i64,
    #[serde(default)]
    pub note: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub gcal_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub gcal_calendar_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub calendar_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub calendar_color: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub location: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub organizer: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attendees: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub html_link: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileHit {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileCardInfo {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub thumb: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardEntry {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub image: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub read: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConvoEntry {
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub at: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cmd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cmd_ok: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InterruptedStep {
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub args: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InterruptedCheckpoint {
    #[serde(default)]
    pub original_prompt: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub surface: String,
    #[serde(default)]
    pub steps: Vec<InterruptedStep>,
    #[serde(default)]
    pub partial_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSession {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub entries: Vec<ConvoEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupted: Option<InterruptedCheckpoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AiMemoryEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub fact: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifEntry {
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub raw_app: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub launch: String,
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub jid: String,
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub read: bool,
    #[serde(default)]
    pub chat: String,
    #[serde(default)]
    pub logo: String,
    #[serde(default)]
    pub actions: Vec<crate::events::ToastAction>,
    #[serde(default)]
    pub inputs: Vec<crate::events::ToastInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FocusLogEntry {
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub minutes: i32,
}

pub fn tr<'a>(is_id: bool, en: &'a str, id: &'a str) -> &'a str {
    if is_id {
        id
    } else {
        en
    }
}

pub fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Formats a local timestamp as `"14:05"` (24h) or `"2:05 PM"` (12h).
pub fn format_time_local(dt: &chrono::DateTime<chrono::Local>, is_24h: bool) -> String {
    let (hm, ampm) = format_clock_parts(dt, is_24h);
    match ampm {
        Some(ap) => format!("{} {}", hm, ap),
        None => hm,
    }
}

/// Splits a local timestamp into `(main_hm, optional_ampm)` for styled clock rendering.
pub fn format_clock_parts(
    dt: &chrono::DateTime<chrono::Local>,
    is_24h: bool,
) -> (String, Option<String>) {
    if is_24h {
        (dt.format("%H:%M").to_string(), None)
    } else {
        let raw = dt.format("%I:%M").to_string();
        let trimmed = raw.strip_prefix('0').unwrap_or(&raw).to_string();
        (trimmed, Some(dt.format("%p").to_string()))
    }
}

/// Formats a Unix-millisecond epoch timestamp in local time according to `is_24h`.
pub fn format_epoch_time(epoch_ms: i64, is_24h: bool) -> String {
    chrono::DateTime::from_timestamp_millis(epoch_ms)
        .map(|dt| format_time_local(&dt.with_timezone(&chrono::Local), is_24h))
        .unwrap_or_default()
}

/// Formats a stored `"HH:MM"` (or `"H:MM"` / `"HH.MM"`) string in 24h (`"21:30"`) or 12h (`"9:30 PM"`).
pub fn format_hhmm_str(raw: &str, is_24h: bool) -> String {
    let trimmed = raw.trim();
    let clean = trimmed.replace('.', ":");
    let Some((h_s, m_s)) = clean.split_once(':') else {
        return trimmed.to_string();
    };
    let Ok(hh) = h_s.trim().parse::<u32>() else {
        return trimmed.to_string();
    };
    let Ok(mm) = m_s.trim().parse::<u32>() else {
        return trimmed.to_string();
    };
    if hh >= 24 || mm >= 60 {
        return trimmed.to_string();
    }
    if is_24h {
        format!("{:02}:{:02}", hh, mm)
    } else {
        let hr12 = match hh % 12 {
            0 => 12,
            h => h,
        };
        let mer = if hh < 12 { "AM" } else { "PM" };
        format!("{}:{:02} {}", hr12, mm, mer)
    }
}

#[cfg(test)]
mod tests {
    use super::{format_clock_parts, format_hhmm_str, format_time_local, Settings};
    use chrono::TimeZone;
    use serde_json::json;

    #[test]
    fn settings_from_value_accepts_float_focus_minutes_without_resetting_toggles() {
        let s = Settings::from_value(&json!({
            "focusMinutes": 0.16666666666666666,
            "showTasks": true,
            "showAvatar": true,
            "avatar": "cloud"
        }));
        assert_eq!(s.focus_minutes, 1);
        assert!(s.show_tasks);
        assert!(s.show_avatar);
        assert_eq!(s.avatar, "cloud");
    }

    #[test]
    fn notch_scale_maps_known_sizes_and_defaults() {
        let mut s = Settings::default();
        assert_eq!(s.notch_scale(), 1.0);
        s.notch_size = "small".to_string();
        assert_eq!(s.notch_scale(), 0.86);
        s.notch_size = "large".to_string();
        assert_eq!(s.notch_scale(), 1.14);
        s.notch_size = "unknown".to_string();
        assert_eq!(s.notch_scale(), 1.0);
    }

    #[test]
    fn fresh_install_leaves_router_url_empty() {
        assert!(Settings::default().dn_router_base_url.is_empty());
        assert!(Settings::from_value(&json!({})).dn_router_base_url.is_empty());
        assert_eq!(Settings::from_value(&json!({})).dn_ai_primary_provider, "auto");
    }

    #[test]
    fn time_format_defaults_to_24h_and_formats_both_modes() {
        assert!(Settings::default().is_24h());
        assert_eq!(Settings::from_value(&json!({})).time_format, "24h");
        assert!(!Settings::from_value(&json!({ "timeFormat": "12h" })).is_24h());
        assert!(Settings::from_value(&json!({ "timeFormat": "invalid" })).is_24h());

        let dt = chrono::Local.with_ymd_and_hms(2026, 11, 28, 14, 5, 0).single().unwrap();
        assert_eq!(format_time_local(&dt, true), "14:05");
        assert_eq!(format_time_local(&dt, false), "2:05 PM");
        assert_eq!(format_clock_parts(&dt, true), ("14:05".to_string(), None));
        assert_eq!(
            format_clock_parts(&dt, false),
            ("2:05".to_string(), Some("PM".to_string()))
        );

        assert_eq!(format_hhmm_str("00:05", true), "00:05");
        assert_eq!(format_hhmm_str("00:05", false), "12:05 AM");
        assert_eq!(format_hhmm_str("09:30", true), "09:30");
        assert_eq!(format_hhmm_str("09:30", false), "9:30 AM");
        assert_eq!(format_hhmm_str("12:00", false), "12:00 PM");
        assert_eq!(format_hhmm_str("21:45", true), "21:45");
        assert_eq!(format_hhmm_str("21:45", false), "9:45 PM");
    }

    #[test]
    fn ui_language_defaults_to_en_and_accepts_id() {
        assert_eq!(Settings::from_value(&json!({})).ui_language, "en");
        assert!(!Settings::from_value(&json!({})).is_id());
        assert!(Settings::from_value(&json!({ "uiLanguage": "id" })).is_id());
        assert!(!Settings::from_value(&json!({ "uiLanguage": "fr" })).is_id());
    }

    #[test]
    fn shell_mode_defaults_to_notch_and_accepts_island() {
        assert!(!Settings::default().is_island());
        assert_eq!(Settings::from_value(&json!({})).shell_mode, "notch");
        assert!(Settings::from_value(&json!({ "shellMode": "island" })).is_island());
        assert!(!Settings::from_value(&json!({ "shellMode": "invalid" })).is_island());
    }

    #[test]
    fn enforces_max_four_home_cards_and_migrates_legacy_limits() {
        let s = Settings::from_value(&json!({
            "showAvatar": true,
            "showMusic": true,
            "showTasks": true,
            "showStatus": true,
            "showAiUsage": true,
            "hiddenLimits": ["agy_5h", "agy_weekly"]
        }));
        assert_eq!(s.active_home_card_count(), 4);
        assert!(!s.show_ai_usage);
        assert_eq!(s.hidden_limits, vec!["agy".to_string()]);

        let s_partial = Settings::from_value(&json!({
            "hiddenLimits": ["agy_5h"]
        }));
        assert!(s_partial.hidden_limits.is_empty());
    }

    #[test]
    fn weather_saved_cities_and_two_finger_swipe_defaults_and_migrations() {
        let def = Settings::default();
        assert!(def.two_finger_swipe);
        assert!(def.weather_saved_cities.is_empty());

        let parsed = Settings::from_value(&json!({
            "twoFingerSwipe": false,
            "weatherLocation": "Kota Purwokerto",
            "weatherSavedCities": ["  Jakarta ", "jakarta", "Bangkok", "", "  Tokyo "]
        }));
        assert!(!parsed.two_finger_swipe);
        assert_eq!(
            parsed.weather_saved_cities,
            vec![
                "Jakarta".to_string(),
                "Bangkok".to_string(),
                "Tokyo".to_string(),
                "Purwokerto".to_string()
            ]
        );
    }
}
