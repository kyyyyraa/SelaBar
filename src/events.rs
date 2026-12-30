use crossbeam_channel::{unbounded, Receiver, Sender};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const WM_APP_WAKE: u32 = 0x8001;
pub const WM_APP_SYNC_ZORDER: u32 = 0x8005;
pub const WM_APP_START_FILE_DRAG: u32 = 0x8006;
pub const WM_APP_REVEAL: u32 = 0x8007;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct HwndHandle(pub isize);

impl HwndHandle {
    pub fn is_valid(self) -> bool {
        self.0 != 0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ApprovalOption {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
pub enum MirrorCardStatus {
    #[default]
    None,
    SendingToAntigravity,
    AnswerInAntigravityApp,
    AnswerInAntigravityTerminal,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ApprovalRequest {
    pub id: String,
    pub tool: String,
    #[serde(default, alias = "provider", alias = "client", alias = "app")]
    pub source: String,
    #[serde(default)]
    pub kind: String, // "approval" | "question" | "dismiss"
    pub title: String,
    pub detail: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub ts: u64,
    #[serde(default)]
    pub options: Vec<ApprovalOption>,
    #[serde(default)]
    pub multi_select: bool,
    #[serde(default)]
    pub conversation_id: String,
    #[serde(default)]
    pub last_user_input: String,
    #[serde(default)]
    pub transcript_path: String,
    #[serde(default)]
    pub question_count: usize,
    #[serde(default)]
    pub mirror_mode: bool,
    #[serde(default)]
    pub mirror_status: MirrorCardStatus,
}

#[derive(Debug, Clone, Default)]
pub struct PrivacySnapshot {
    pub mic: bool,
    pub camera: bool,
    pub mic_apps: Vec<String>,
    pub camera_apps: Vec<String>,
    pub live_mic_apps: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioDeviceKind {
    #[default]
    Speaker,
    Headphones,
    Bluetooth,
    Monitor,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioOutputDevice {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub kind: AudioDeviceKind,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOutputSnapshot {
    pub volume_pct: u8,
    pub muted: bool,
    pub devices: Vec<AudioOutputDevice>,
}

impl Default for AudioOutputSnapshot {
    fn default() -> Self {
        Self {
            volume_pct: 50,
            muted: false,
            devices: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SmtcSessionInfo {
    pub source_app_id: String,
    pub source_service: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub position_sec: f64,
    pub duration_sec: f64,
    pub thumbnail_bytes: Option<Vec<u8>>,
    pub thumbnail_mime: Option<String>,
    pub accent_tint: Option<(u8, u8, u8)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToastAction {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub args: String,
    #[serde(default)]
    pub activation_type: String,
    #[serde(default)]
    pub input_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToastInput {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub placeholder: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeetingProvider {
    GoogleMeet,
    Zoom,
    Teams,
}

impl MeetingProvider {
    pub fn label(&self) -> &'static str {
        match self {
            MeetingProvider::GoogleMeet => "Google Meet",
            MeetingProvider::Zoom => "Zoom",
            MeetingProvider::Teams => "Microsoft Teams",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingLink {
    pub provider: MeetingProvider,
    pub url: String,
    pub code: String,
    pub pwd: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HourlyWeatherPoint {
    pub hour_label: String,
    pub temp_c: f32,
    pub weather_code: i64,
    pub is_day: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeatherGeoCandidate {
    pub name: String,
    pub admin: String,
    pub country: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeatherSnapshot {
    pub city: String,
    pub temp_c: f32,
    pub high_c: f32,
    pub low_c: f32,
    pub weather_code: i64,
    pub is_day: bool,
    pub condition: String,
    pub hourly: Vec<HourlyWeatherPoint>,
    pub fetched_at_ms: u64,
    pub auto_detected: bool,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhonePeerInfo {
    pub id: String,
    pub device: String,
    pub address: String,
    pub code: String,
    pub allowed: bool,
    pub uploaded_count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhoneShareSnapshot {
    pub running: bool,
    pub url: String,
    pub lan_ip: String,
    pub qr_size: usize,
    pub qr_modules: Vec<bool>,
    pub asking: Vec<PhonePeerInfo>,
    pub connected: Vec<PhonePeerInfo>,
    pub received_total: usize,
    pub error: String,
}

#[derive(Debug, Clone, Default)]
pub struct NotifPayload {
    pub id: String,
    pub launch: String,
    pub app: String,
    pub raw_app: String,
    pub site: String,
    pub chat: String,
    pub title: String,
    pub body: String,
    pub logo: String,
    pub at: String,
    pub jid: String,
    pub scenario: String,
    pub is_call: bool,
    pub actions: Vec<ToastAction>,
    pub inputs: Vec<ToastInput>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PttMode {
    Command,
    Dictate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PttAbortReason {
    Command,
    Dictate,
    User,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub id: String,
    pub label: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_width: u32,
    pub work_height: u32,
    pub scale_factor: f64,
    pub is_primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatteryState {
    pub level: f64,
    pub charging: bool,
    pub supported: bool,
}

impl Default for BatteryState {
    fn default() -> Self {
        Self {
            level: 1.0,
            charging: false,
            supported: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LiveUsage {
    pub cpu: f32,
    pub gpu: f32,
    pub mem: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AiUsageWindow {
    pub label: String,         // e.g. "5h", "7d", "30d", "Daily"
    pub used_pct: f32,         // 0..100
    pub remaining_pct: f32,    // 0..100
    pub ring_fill: f32,        // 0..1 (remaining fraction for arc)
    pub reset_label: String,   // e.g. "Resets in 25m"
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AiLimitItem {
    pub id: String,
    pub provider: String,
    pub label: String,
    pub window: String,
    pub plan_label: String,
    pub used_pct: f32,
    pub ring_fill: f32,
    pub center_text: String,
    pub reset_label: String,
    pub detail: String,
    pub installed: bool,
    pub outer_window: Option<AiUsageWindow>,
    pub inner_window: Option<AiUsageWindow>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenBotAgentInfo {
    pub id: String,
    pub name: String,
    pub model: String,
    pub description: String,
    pub thread_id: String,
    pub avatar_seed: String,
    pub avatar_hue: Option<i32>,
    pub avatar_color: String,
    pub avatar_url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenBotChannelInfo {
    pub id: String,
    pub name: String,
    pub member_ids: Vec<String>,
    pub lead_agent_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenBotChatMessage {
    pub id: String,
    pub is_user: bool,
    pub sender_id: String,
    pub sender_name: String,
    pub text: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledApp {
    pub id: String,
    pub name: String,
    pub aumid: String,
    pub path: String,
    pub use_count: u32,
}

#[derive(Debug, Clone)]
pub struct VoiceStepStatus {
    pub label: String,
    pub state: StepProgress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepProgress {
    Pending,
    Active,
    Done,
    Failed,
}

#[derive(Debug, Clone)]
pub struct LrcLine {
    pub t_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct LrcResult {
    pub key: String,
    pub status: String, // "no-track" | "loading" | "synced" | "plain" | "instrumental" | "not-found" | "error"
    pub lines: Vec<LrcLine>,
    pub plain: Option<String>,
    pub track_name: String,
    pub artist_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GuideAnnotation {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub step_index: u32,
    pub total_steps: u32,
    pub rect: (i32, i32, i32, i32),
    pub kind: String,
    pub auto_advance_on_click: bool,
    #[serde(default)]
    pub points: Vec<(i32, i32)>,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub persistent: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GpuReadinessInfo {
    pub gpu_name: String,
    pub vendor: String,
    pub vram_mb: u64,
    pub has_cuda_driver: bool,
    pub suitable_for_dexter: bool,
    pub recommended: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DexterStatusSnapshot {
    pub gpu: GpuReadinessInfo,
    pub model_installed: bool,
    pub model_size_mb: f32,
    #[serde(default)]
    pub runtime_installed: bool,
    #[serde(default)]
    pub server_starting: bool,
    pub server_reachable: bool,
    pub server_model_label: String,
    pub status_msg: String,
}

#[derive(Debug, Clone)]
pub enum UiEvent {
    PrivacyChanged(PrivacySnapshot),
    FilesDragEnter,
    FilesDragLeave,
    ShelfDropped(Vec<String>),
    FileDragOutFinished,
    AiApprovalRequested(ApprovalRequest),
    AiApprovalDismissed { id: String },
    AiConversationDismissed { conversation_id: String },
    AiApprovalPromotedToMirror { id: String },
    AiApprovalMirrorStatus { id: String, status: MirrorCardStatus },
    CursorMoved { x: i32, y: i32 },
    ClipboardNew {
        text: String,
        image_bmp_data_url: String,
        kind: String,
        at_ms: u64,
    },
    NotifArrived(NotifPayload),
    NotifRemoved(String),
    IncomingCallDetected(NotifPayload),
    IncomingCallDismissed,
    WeatherUpdated(WeatherSnapshot),
    WeatherCitySnapshot {
        key: String,
        snapshot: WeatherSnapshot,
    },
    WeatherCitySearchResult {
        query: String,
        results: Vec<WeatherGeoCandidate>,
        error: String,
    },
    PhoneShareUpdated(PhoneShareSnapshot),
    PhoneFileReceived {
        filename: String,
        path: String,
    },
    LocalTtsDirPicked(String),
    RevealRequested,
    ScreenshotNew(String),
    SmtcNowPlaying(Option<SmtcSessionInfo>),
    SmtcHdArtLoaded {
        track_key: String,
        bytes: Vec<u8>,
        tint: Option<(u8, u8, u8)>,
    },
    SmtcPosition {
        pos_ms: u64,
        playing: bool,
        raw_pos_ms: u64,
        last_updated_ticks: i64,
        dur_ms: u64,
    },
    LrcLoaded(LrcResult),
    AudioOutputsUpdated(AudioOutputSnapshot),
    StoreChanged { key: String, value: Value },
    NotchTucked(bool),
    HotkeyPttStart { mode: PttMode },
    HotkeyPttAbort { mode: PttAbortReason },
    HotkeyFinishPtt,
    HotkeyVoiceStop,
    HotkeyOpenChat,
    HotkeyOpenAsk,
    HotkeyScreenAi,
    ScreenAiCaptured {
        ok: bool,
        path: String,
        size_bytes: u64,
        err: String,
    },
    HotkeyRegistrationFailures(Vec<String>),
    VoiceState {
        gen: u64,
        status: String,
        text: String,
        steps: Option<Vec<VoiceStepStatus>>,
    },
    VoiceRms([f32; 5]),
    VoiceLiveActive(bool),
    VoiceMicTestResult { ok: bool, text: String },
    WhisperDownloadPrompt,
    WhisperDownloadProgress {
        stage: String,
        downloaded_mb: f32,
        total_mb: f32,
        pct: f32,
    },
    WhisperDownloadDone { ok: bool, msg: String },
    AskHarnessStep {
        run_id: u64,
        step_label: String,
        cmd_display: Option<String>,
        done: bool,
        ok: bool,
    },
    AskInlineApproval {
        run_id: u64,
        req: ApprovalRequest,
    },
    AskResponse {
        run_id: u64,
        ok: bool,
        text: String,
        proposal: Option<ScheduleProposal>,
    },
    TranslateResult {
        req_id: u64,
        ok: bool,
        translated: String,
        detected_lang: Option<String>,
        provider: String,
    },
    ConvoThinking(bool),
    ConvoHarnessStep {
        cmd: String,
        running: bool,
        ok: Option<bool>,
    },
    ConvoAiDoneNotification { title: String, body: String },
    RouterModelsResult {
        provider: String,
        ok: bool,
        models: Vec<String>,
        msg: String,
    },
    OpenBotProbeResult {
        ok: bool,
        agents: Vec<(String, String)>,
        message: String,
    },
    OpenBotWorkspaceLoaded {
        agents: Vec<OpenBotAgentInfo>,
        channels: Vec<OpenBotChannelInfo>,
    },
    OpenBotHistoryLoaded {
        target_key: String,
        messages: Vec<OpenBotChatMessage>,
    },
    OpenBotReplyArrived {
        target_key: String,
        message: OpenBotChatMessage,
    },
    OpenBotTurnFinished {
        target_key: String,
        error: Option<String>,
    },
    AiWorkspaceDirPicked(String),
    AgentHooksSynced {
        ok: bool,
        message: String,
    },
    LocalTtsRescanned {
        count: usize,
        message: String,
    },
    SoulMdReloaded {
        text: String,
        date_str: String,
        ok: bool,
        err: String,
    },
    GcalAuthLinkReady {
        url: String,
        auto_opened: bool,
    },
    GcalAuthDone {
        ok: bool,
        email: String,
        message: String,
    },
    GcalSyncDone {
        ok: bool,
        count: usize,
        message: String,
    },
    OpenIntegrationSettings {
        target: String,
        open_guide: bool,
    },
    UpdateCheckDone {
        manual: bool,
        outcome: crate::backend::updater::UpdateCheckOutcome,
    },
    UpdateDownloadDone { ok: bool, msg: String },
    OpenUpdateSettings,
    BatteryUpdated(BatteryState),
    NetworkChanged { connected: bool },
    LiveUsageUpdated(LiveUsage),
    AiLimitsUpdated(Vec<AiLimitItem>),
    PhotoPicked(String),
    OutsideClick,
    DisplaysChanged(Vec<DisplayInfo>),
    FollowDisplayChanged(String),
    WindowBoundsResynced,
    RequestRedraw,
    SetClickThrough(bool),
    CaptureStatus(String),
    GuideOverlaySet(Vec<GuideAnnotation>),
    GuideOverlayClear,
    GuideStepCompleted {
        id: String,
        step_index: u32,
    },
    RealtimeLiveState {
        active: bool,
        provider: String,
        status: String,
        transcript: String,
    },
    DexterDownloadProgress {
        stage: String,
        downloaded_mb: f32,
        total_mb: f32,
        pct: f32,
    },
    DexterDownloadFinished {
        ok: bool,
        msg: String,
    },
    DexterStatusUpdated(DexterStatusSnapshot),
    AiKillSwitchTriggered,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleProposal {
    pub title: String,
    pub at_iso: String, // YYYY-MM-DDTHH:MM
    pub note: String,
}

#[derive(Clone)]
pub struct UiSender {
    tx: Sender<UiEvent>,
    hwnd: std::sync::Arc<std::sync::atomic::AtomicIsize>,
}

impl UiSender {
    pub fn pair() -> (Self, Receiver<UiEvent>) {
        let (tx, rx) = unbounded();
        (
            Self {
                tx,
                hwnd: std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(0)),
            },
            rx,
        )
    }

    pub fn set_hwnd(&self, hwnd: HwndHandle) {
        self.hwnd.store(hwnd.0, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn get_hwnd(&self) -> HwndHandle {
        HwndHandle(self.hwnd.load(std::sync::atomic::Ordering::SeqCst))
    }

    pub fn send(&self, ev: UiEvent) {
        let _ = self.tx.send(ev);
        let h = self.hwnd.load(std::sync::atomic::Ordering::Relaxed);
        if h != 0 {
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    h as windows_sys::Win32::Foundation::HWND,
                    WM_APP_WAKE,
                    0,
                    0,
                );
            }
        }
    }
}
