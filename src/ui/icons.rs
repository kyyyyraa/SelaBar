//! Embedded Lucide 24x24 vector icons and file-type badge SVGs for DeskNotch.
//! Rendered at exact physical device pixels via `usvg` + `resvg` + `tiny-skia` and cached as Direct2D bitmaps.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconId {
    Home,
    Clock,
    Folder,
    FolderOpen,
    Music,
    Calendar,
    Chat,
    Bell,
    BellOff,
    Pin,
    Settings,
    Plus,
    Close,
    Check,
    Trash,
    Search,
    ExternalLink,
    FileOutput,
    Clipboard,
    Copy,
    FileText,
    Image,
    Link,
    TypeText,
    AlignLeft,
    Teleprompter,
    Play,
    Pause,
    SkipBack,
    SkipForward,
    RotateCcw,
    RotateCw,
    Mic,
    MicOff,
    Volume,
    VolumeCone,
    Camera,
    Monitor,
    Sun,
    Moon,
    Cloud,
    CloudSun,
    CloudRain,
    CloudLightning,
    CloudFog,
    CloudSnow,
    Sparkles,
    Send,
    Cpu,
    Keyboard,
    Globe,
    Shield,
    Headphones,
    Battery,
    Bluetooth,
    Wifi,
    Terminal,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    Edit,
    Eye,
    EyeOff,
    Sliders,
    Layers,
    Zap,
    AlertCircle,
    Download,
    Refresh,
    ArrowUp,
    Phone,
    PhoneOff,
    Video,
    Smartphone,
    Upload,
    Lock,
    Heart,
    Star,
    Languages,
    ArrowLeftRight,
    MapPin,
    Users,
    Map,
    LogoGemini,
    LogoAntigravity,
    LogoOpenAi,
    LogoClaude,
    LogoOpenCode,
    LogoZCode,
    LogoOpenBot,
    LogoGmail,
    LogoGitHub,
}

impl IconId {
    pub fn key(&self) -> &'static str {
        match self {
            IconId::Home => "home",
            IconId::Clock => "clock",
            IconId::Folder => "folder",
            IconId::FolderOpen => "folder-open",
            IconId::Music => "music",
            IconId::Calendar => "calendar",
            IconId::Chat => "chat",
            IconId::Bell => "bell",
            IconId::BellOff => "bell-off",
            IconId::Pin => "pin",
            IconId::Settings => "settings",
            IconId::Plus => "plus",
            IconId::Close => "close",
            IconId::Check => "check",
            IconId::Trash => "trash",
            IconId::Search => "search",
            IconId::ExternalLink => "ext",
            IconId::FileOutput => "file-out",
            IconId::Clipboard => "clip",
            IconId::Copy => "copy",
            IconId::FileText => "file",
            IconId::Image => "image",
            IconId::Link => "link",
            IconId::TypeText => "text",
            IconId::AlignLeft => "align-left",
            IconId::Teleprompter => "teleprompter",
            IconId::Play => "play",
            IconId::Pause => "pause",
            IconId::SkipBack => "prev",
            IconId::SkipForward => "next",
            IconId::RotateCcw => "ccw",
            IconId::RotateCw => "cw",
            IconId::Mic => "mic",
            IconId::MicOff => "mic-off",
            IconId::Volume => "vol",
            IconId::VolumeCone => "vol-cone",
            IconId::Camera => "cam",
            IconId::Monitor => "mon",
            IconId::Sun => "sun",
            IconId::Moon => "moon",
            IconId::Cloud => "cloud",
            IconId::CloudSun => "cloud-sun",
            IconId::CloudRain => "cloud-rain",
            IconId::CloudLightning => "cloud-bolt",
            IconId::CloudFog => "cloud-fog",
            IconId::CloudSnow => "cloud-snow",
            IconId::Sparkles => "spark",
            IconId::Send => "send",
            IconId::Cpu => "cpu",
            IconId::Keyboard => "kbd",
            IconId::Globe => "globe",
            IconId::Shield => "shield",
            IconId::Headphones => "hp",
            IconId::Battery => "bat",
            IconId::Bluetooth => "bt",
            IconId::Wifi => "wifi",
            IconId::Terminal => "term",
            IconId::ChevronLeft => "chev-l",
            IconId::ChevronRight => "chev-r",
            IconId::ChevronDown => "chev-d",
            IconId::Edit => "edit",
            IconId::Eye => "eye",
            IconId::EyeOff => "eye-off",
            IconId::Sliders => "sliders",
            IconId::Layers => "layers",
            IconId::Zap => "zap",
            IconId::AlertCircle => "alert",
            IconId::Download => "dl",
            IconId::Refresh => "refresh",
            IconId::ArrowUp => "arrow-up",
            IconId::Phone => "phone",
            IconId::PhoneOff => "phone-off",
            IconId::Video => "video",
            IconId::Smartphone => "smartphone",
            IconId::Upload => "upload",
            IconId::Lock => "lock",
            IconId::Heart => "heart",
            IconId::Star => "star",
            IconId::Languages => "languages",
            IconId::ArrowLeftRight => "arrow-lr",
            IconId::MapPin => "map-pin",
            IconId::Users => "users",
            IconId::Map => "map",
            IconId::LogoGemini => "logo-gemini",
            IconId::LogoAntigravity => "logo-antigravity",
            IconId::LogoOpenAi => "logo-openai",
            IconId::LogoClaude => "logo-claude",
            IconId::LogoOpenCode => "logo-opencode",
            IconId::LogoZCode => "logo-zcode",
            IconId::LogoOpenBot => "logo-openbot",
            IconId::LogoGmail => "logo-gmail",
            IconId::LogoGitHub => "logo-github",
        }
    }

    pub fn svg_markup(&self, color_hex: &str, stroke_width: f32) -> String {
        match self {
            IconId::LogoGmail => {
                return r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#4285F4" d="M22.56 12.25c0-.78-.07-1.53-.2-2.25H12v4.26h5.92c-.26 1.37-1.04 2.53-2.21 3.31v2.77h3.57c2.08-1.92 3.28-4.74 3.28-8.09z" opacity="0"/><path fill="#4285F4" d="M3 18.2V9.8l4.5 3.38V19.5H4.3A1.3 1.3 0 0 1 3 18.2z"/><path fill="#34A853" d="M16.5 19.5v-6.32L21 9.8v8.4a1.3 1.3 0 0 1-1.3 1.3h-3.2z"/><path fill="#FBBC05" d="M16.5 13.18V7.2l3.14-2.35A1.3 1.3 0 0 1 21.7 5.9v3.9l-5.2 3.38z"/><path fill="#EA4335" d="M7.5 13.18V7.2L12 10.58 16.5 7.2v5.98L12 16.56l-4.5-3.38z"/><path fill="#C5221F" d="M2.3 5.9a1.3 1.3 0 0 1 2.06-1.05L7.5 7.2v5.98L2.3 9.8V5.9z"/></svg>"##.to_string();
            }
            IconId::LogoOpenBot => {
                return r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2" y="4.5" width="20" height="15" rx="7.5" fill="#8B5CF6"/><rect x="5" y="6.3" width="14" height="3.2" rx="1.6" fill="#FFFFFF" opacity="0.22"/><rect x="8.1" y="9.4" width="2.4" height="5.2" rx="1.2" fill="#FFFFFF"/><rect x="13.5" y="9.4" width="2.4" height="5.2" rx="1.2" fill="#FFFFFF"/></svg>"##.to_string();
            }
            IconId::Sun => {
                return r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><radialGradient id="sg" cx="50%" cy="50%" r="50%"><stop offset="0%" stop-color="#FFE066" stop-opacity="0.55"/><stop offset="62%" stop-color="#FF9F1C" stop-opacity="0.18"/><stop offset="100%" stop-color="#FF9F1C" stop-opacity="0"/></radialGradient><linearGradient id="sb" x1="25%" y1="15%" x2="78%" y2="85%"><stop offset="0%" stop-color="#FFF3A1"/><stop offset="48%" stop-color="#FFC42E"/><stop offset="100%" stop-color="#FF8C00"/></linearGradient></defs><circle cx="16" cy="16" r="14.5" fill="url(#sg)"/><circle cx="16" cy="16" r="8.6" fill="url(#sb)"/><ellipse cx="13.4" cy="12.8" rx="3.4" ry="2.2" transform="rotate(-24 13.4 12.8)" fill="#FFFFFF" opacity="0.40"/></svg>"##.to_string();
            }
            IconId::Moon => {
                return r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="mg" x1="20%" y1="10%" x2="82%" y2="90%"><stop offset="0%" stop-color="#F8FAFC"/><stop offset="55%" stop-color="#CBD5E1"/><stop offset="100%" stop-color="#8FA3BF"/></linearGradient></defs><path d="M21.8 19.6A9.4 9.4 0 0 1 12.4 7.2a9.8 9.8 0 1 0 12.4 12.4c-.98.06-2.02.04-3 0z" fill="url(#mg)"/><circle cx="23.5" cy="8.2" r="1.35" fill="#E2E8F0" opacity="0.9"/><circle cx="26.4" cy="12.5" r="0.95" fill="#CBD5E1" opacity="0.72"/></svg>"##.to_string();
            }
            IconId::Cloud => {
                return r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="c1" x1="35%" y1="10%" x2="62%" y2="96%"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="56%" stop-color="#E6EEF7"/><stop offset="100%" stop-color="#B6C6D9"/></linearGradient><radialGradient id="c2" cx="38%" cy="28%" r="55%"><stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.95"/><stop offset="100%" stop-color="#FFFFFF" stop-opacity="0"/></radialGradient></defs><path d="M23.6 24.8H9.2a6.2 6.2 0 0 1-.8-12.35A8.2 8.2 0 0 1 24 11.4a5.7 5.7 0 0 1-.4 13.4z" fill="url(#c1)"/><circle cx="14.2" cy="13.8" r="6.4" fill="url(#c2)" opacity="0.55"/></svg>"##.to_string();
            }
            IconId::CloudSun => {
                return r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="cs_s" x1="20%" y1="15%" x2="80%" y2="85%"><stop offset="0%" stop-color="#FFF3A1"/><stop offset="50%" stop-color="#FFC226"/><stop offset="100%" stop-color="#FF8A00"/></linearGradient><linearGradient id="cs_c" x1="35%" y1="10%" x2="62%" y2="96%"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="58%" stop-color="#E8F0F8"/><stop offset="100%" stop-color="#B8C8DB"/></linearGradient></defs><circle cx="20.6" cy="11.2" r="6.8" fill="url(#cs_s)"/><ellipse cx="18.6" cy="8.9" rx="2.5" ry="1.5" transform="rotate(-24 18.6 8.9)" fill="#FFFFFF" opacity="0.42"/><path d="M22.8 25.4H9.0a5.8 5.8 0 0 1-.7-11.55A7.6 7.6 0 0 1 22.9 13.0a5.3 5.3 0 0 1-.1 12.4z" fill="url(#cs_c)"/></svg>"##.to_string();
            }
            IconId::CloudRain => {
                return r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="cr_c" x1="35%" y1="8%" x2="62%" y2="96%"><stop offset="0%" stop-color="#F8FAFC"/><stop offset="55%" stop-color="#D7E2EE"/><stop offset="100%" stop-color="#9EB1C7"/></linearGradient><linearGradient id="cr_d" x1="0%" y1="0%" x2="0%" y2="100%"><stop offset="0%" stop-color="#7DD3FC"/><stop offset="100%" stop-color="#2563EB"/></linearGradient></defs><path d="M23.4 20.6H9.0a5.6 5.6 0 0 1-.7-11.15A7.6 7.6 0 0 1 23.1 8.7a5.1 5.1 0 0 1 .3 11.9z" fill="url(#cr_c)"/><path d="M11.6 22.8l-1.5 4.2" stroke="url(#cr_d)" stroke-width="2.3" stroke-linecap="round"/><path d="M16.8 23.2l-1.5 4.8" stroke="url(#cr_d)" stroke-width="2.3" stroke-linecap="round"/><path d="M22.0 22.8l-1.5 4.2" stroke="url(#cr_d)" stroke-width="2.3" stroke-linecap="round"/></svg>"##.to_string();
            }
            IconId::CloudLightning => {
                return r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="cl_c" x1="35%" y1="8%" x2="62%" y2="96%"><stop offset="0%" stop-color="#E8EEF5"/><stop offset="55%" stop-color="#B6C4D6"/><stop offset="100%" stop-color="#7D90A8"/></linearGradient><linearGradient id="cl_b" x1="30%" y1="0%" x2="70%" y2="100%"><stop offset="0%" stop-color="#FEF08A"/><stop offset="50%" stop-color="#FACC15"/><stop offset="100%" stop-color="#EA580C"/></linearGradient></defs><path d="M23.4 20.2H9.0a5.6 5.6 0 0 1-.7-11.15A7.6 7.6 0 0 1 23.1 8.3a5.1 5.1 0 0 1 .3 11.9z" fill="url(#cl_c)"/><path d="M17.2 17.6l-3.8 5.9h3.1l-1.4 5.5 5.4-7.1h-3.2l1.6-4.3z" fill="url(#cl_b)"/></svg>"##.to_string();
            }
            IconId::CloudFog => {
                return r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="cf_c" x1="35%" y1="8%" x2="62%" y2="96%"><stop offset="0%" stop-color="#F8FAFC"/><stop offset="60%" stop-color="#D8E2ED"/><stop offset="100%" stop-color="#A6B7CA"/></linearGradient><linearGradient id="cf_m" x1="0%" y1="0%" x2="100%" y2="0%"><stop offset="0%" stop-color="#CBD5E1" stop-opacity="0.25"/><stop offset="50%" stop-color="#E2E8F0" stop-opacity="0.92"/><stop offset="100%" stop-color="#CBD5E1" stop-opacity="0.25"/></linearGradient></defs><path d="M23.4 20.2H9.0a5.6 5.6 0 0 1-.7-11.15A7.6 7.6 0 0 1 23.1 8.3a5.1 5.1 0 0 1 .3 11.9z" fill="url(#cf_c)"/><rect x="6.5" y="22.8" width="19" height="2.2" rx="1.1" fill="url(#cf_m)"/><rect x="9.0" y="26.6" width="14" height="2.2" rx="1.1" fill="url(#cf_m)"/></svg>"##.to_string();
            }
            IconId::CloudSnow => {
                return r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="cw_c" x1="35%" y1="8%" x2="62%" y2="96%"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="58%" stop-color="#E2EEF9"/><stop offset="100%" stop-color="#B4CBE2"/></linearGradient></defs><path d="M23.4 20.4H9.0a5.6 5.6 0 0 1-.7-11.15A7.6 7.6 0 0 1 23.1 8.5a5.1 5.1 0 0 1 .3 11.9z" fill="url(#cw_c)"/><circle cx="11.0" cy="24.2" r="1.55" fill="#E0F2FE"/><circle cx="16.0" cy="26.6" r="1.65" fill="#BAE6FD"/><circle cx="21.0" cy="24.2" r="1.55" fill="#E0F2FE"/><circle cx="13.5" cy="28.2" r="1.1" fill="#7DD3FC" opacity="0.85"/><circle cx="18.6" cy="28.2" r="1.1" fill="#7DD3FC" opacity="0.85"/></svg>"##.to_string();
            }
            _ => {}
        }
        let pure_fill_viewbox: Option<&'static str> = match self {
            IconId::Heart => Some("0 0 24 24"),
            IconId::LogoGemini => Some("0 0 24 24"),
            IconId::LogoAntigravity => Some("0 0 24 24"),
            IconId::LogoOpenAi => Some("0 0 256 260"),
            IconId::LogoClaude => Some("0 0 248 248"),
            IconId::LogoOpenCode => Some("-30 0 300 300"),
            IconId::LogoZCode => Some("0 0 24 24"),
            IconId::LogoGitHub => Some("0 0 16 16"),
            _ => None,
        };
        let filled = matches!(
            self,
            IconId::Play
                | IconId::Pause
                | IconId::SkipBack
                | IconId::SkipForward
                | IconId::Video
        );
        let body = match self {
            IconId::Home => r#"<path d="M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8"/><path d="M3 10a2 2 0 0 1 .709-1.528l7-5.999a2 2 0 0 1 2.582 0l7 5.999A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#,
            IconId::Clock => r#"<circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/>"#,
            IconId::Folder => r#"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"#,
            IconId::FolderOpen => r#"<path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/>"#,
            IconId::Music => r#"<path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/>"#,
            IconId::Calendar => r#"<path d="M8 2v4"/><path d="M16 2v4"/><rect width="18" height="18" x="3" y="4" rx="2"/><path d="M3 10h18"/>"#,
            IconId::Chat => r#"<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>"#,
            IconId::Bell => r#"<path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/>"#,
            IconId::BellOff => r#"<path d="M8.7 3A6 6 0 0 1 18 8a21.3 21.3 0 0 0 .6 5"/><path d="M17 17H3s3-2 3-9a4.67 4.67 0 0 1 .3-1.7"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/><path d="m2 2 20 20"/>"#,
            IconId::Pin => r#"<path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/>"#,
            IconId::Settings => r#"<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>"#,
            IconId::Plus => r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#,
            IconId::Close => r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#,
            IconId::Check => r#"<path d="M20 6 9 17l-5-5"/>"#,
            IconId::Trash => r#"<path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/>"#,
            IconId::Search => r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#,
            IconId::ExternalLink => r#"<path d="M7 7h10v10"/><path d="M7 17 17 7"/>"#,
            IconId::FileOutput => r#"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/><path d="M9 15l6-6"/><path d="M10 9h5v5"/>"#,
            IconId::Clipboard => r#"<rect width="8" height="4" x="8" y="2" rx="1" ry="1"/><path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/>"#,
            IconId::Copy => r#"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#,
            IconId::FileText => r#"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/><path d="M10 9H8"/><path d="M16 13H8"/><path d="M16 17H8"/>"#,
            IconId::Image => r#"<rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>"#,
            IconId::Link => r#"<path d="M9 17H7A5 5 0 0 1 7 7h2"/><path d="M15 7h2a5 5 0 1 1 0 10h-2"/><line x1="8" x2="16" y1="12" y2="12"/>"#,
            IconId::TypeText => r#"<polyline points="4 7 4 4 20 4 20 7"/><line x1="9" x2="15" y1="20" y2="20"/><line x1="12" x2="12" y1="4" y2="20"/>"#,
            IconId::AlignLeft => r#"<line x1="21" x2="3" y1="6" y2="6"/><line x1="15" x2="3" y1="12" y2="12"/><line x1="17" x2="3" y1="18" y2="18"/>"#,
            IconId::Teleprompter => r#"<rect width="20" height="14" x="2" y="3.5" rx="2.5"/><path d="M6.5 8.5h11"/><path d="M8.5 12.5h7"/><path d="M8 21h8"/>"#,
            IconId::Play => r#"<polygon points="6 3 20 12 6 21 6 3"/>"#,
            IconId::Pause => r#"<rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/>"#,
            IconId::SkipBack => r#"<polygon points="19 20 9 12 19 4 19 20"/><line x1="5" x2="5" y1="19" y2="5" stroke-width="2.2"/>"#,
            IconId::SkipForward => r#"<polygon points="5 4 15 12 5 20 5 4"/><line x1="19" x2="19" y1="5" y2="19" stroke-width="2.2"/>"#,
            IconId::RotateCcw => r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/>"#,
            IconId::RotateCw => r#"<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/>"#,
            IconId::Mic => r#"<path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3Z"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><line x1="12" x2="12" y1="19" y2="22"/>"#,
            IconId::MicOff => r#"<line x1="2" x2="22" y1="2" y2="22"/><path d="M18.89 13.23A7.12 7.12 0 0 0 19 12v-2"/><path d="M5 10v2a7 7 0 0 0 12 5"/><path d="M15 9.34V5a3 3 0 0 0-5.68-1.33"/><path d="M9 9v3a3 3 0 0 0 5.12 2.12"/><line x1="12" x2="12" y1="19" y2="22"/>"#,
            IconId::Volume => r#"<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/>"#,
            IconId::VolumeCone => r#"<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/>"#,
            IconId::Camera => r#"<path d="M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z"/><circle cx="12" cy="13" r="3"/>"#,
            IconId::Monitor => r#"<rect width="20" height="14" x="2" y="3" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/>"#,
            IconId::Sun => r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/>"#,
            IconId::Moon => r#"<path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/>"#,
            IconId::Cloud => r#"<path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z"/>"#,
            IconId::CloudSun => r#"<path d="M12 2v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="M20 12h2"/><path d="m19.07 4.93-1.41 1.41"/><path d="M15.947 12.65a4 4 0 0 0-5.925-4.128"/><path d="M13 22H7a5 5 0 1 1 4.9-6H13a3 3 0 0 1 0 6Z"/>"#,
            IconId::CloudRain => r#"<path d="M4 14.899A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.242"/><path d="M16 14v6"/><path d="M8 14v6"/><path d="M12 16v6"/>"#,
            IconId::CloudLightning => r#"<path d="M6 16.326A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 .5 8.973"/><path d="m13 12-3 5h4l-3 5"/>"#,
            IconId::CloudFog => r#"<path d="M4 14.899A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.242"/><path d="M16 17H7"/><path d="M17 21H9"/>"#,
            IconId::CloudSnow => r#"<path d="M4 14.899A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.242"/><path d="M8 15h.01"/><path d="M8 19h.01"/><path d="M12 17h.01"/><path d="M12 21h.01"/><path d="M16 15h.01"/><path d="M16 19h.01"/>"#,
            IconId::Sparkles => r#"<path d="M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z"/>"#,
            IconId::Send => r#"<path d="m22 2-7 20-4-9-9-4Z"/><path d="M22 2 11 13"/>"#,
            IconId::Cpu => r#"<rect width="16" height="16" x="4" y="4" rx="2"/><rect width="6" height="6" x="9" y="9" rx="1"/><path d="M15 2v2"/><path d="M15 20v2"/><path d="M2 15h2"/><path d="M2 9h2"/><path d="M20 15h2"/><path d="M20 9h2"/><path d="M9 2v2"/><path d="M9 20v2"/>"#,
            IconId::Keyboard => r#"<rect width="20" height="16" x="2" y="4" rx="2"/><path d="M6 8h.01"/><path d="M10 8h.01"/><path d="M14 8h.01"/><path d="M18 8h.01"/><path d="M8 12h.01"/><path d="M12 12h.01"/><path d="M16 12h.01"/><path d="M7 16h10"/>"#,
            IconId::Globe => r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>"#,
            IconId::Shield => r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/>"#,
            IconId::Headphones => r#"<path d="M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3"/>"#,
            IconId::Battery => r#"<rect width="16" height="10" x="2" y="7" rx="2" ry="2"/><line x1="22" x2="22" y1="11" y2="13"/>"#,
            IconId::Bluetooth => r#"<path d="m7 7 10 10-5 5V2l5 5L7 17"/>"#,
            IconId::Wifi => r#"<path d="M12 20h.01"/><path d="M2 8.82a15 15 0 0 1 20 0"/><path d="M5 12.859a10 10 0 0 1 14 0"/><path d="M8.5 16.429a5 5 0 0 1 7 0"/>"#,
            IconId::Terminal => r#"<polyline points="4 17 10 11 4 5"/><line x1="12" x2="20" y1="19" y2="19"/>"#,
            IconId::ChevronLeft => r#"<path d="m15 18-6-6 6-6"/>"#,
            IconId::ChevronRight => r#"<path d="m9 18 6-6-6-6"/>"#,
            IconId::ChevronDown => r#"<path d="m6 9 6 6 6-6"/>"#,
            IconId::Edit => r#"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/>"#,
            IconId::Eye => r#"<path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/><circle cx="12" cy="12" r="3"/>"#,
            IconId::EyeOff => r#"<path d="M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49"/><path d="M14.084 14.158a3 3 0 0 1-4.242-4.242"/><path d="M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143"/><path d="m2 2 20 20"/>"#,
            IconId::Sliders => r#"<line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/>"#,
            IconId::Layers => r#"<path d="m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/>"#,
            IconId::Zap => r#"<path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"/>"#,
            IconId::AlertCircle => r#"<circle cx="12" cy="12" r="10"/><line x1="12" x2="12" y1="8" y2="12"/><line x1="12" x2="12.01" y1="16" y2="16"/>"#,
            IconId::Download => r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" x2="12" y1="15" y2="3"/>"#,
            IconId::Refresh => r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"#,
            IconId::ArrowUp => r#"<path d="m5 12 7-7 7 7"/><path d="M12 19V5"/>"#,
            IconId::Phone => r#"<path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.79 19.79 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6 19.79 19.79 0 0 1-3.07-8.67A2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72 12.84 12.84 0 0 0 .7 2.81 2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45 12.84 12.84 0 0 0 2.81.7A2 2 0 0 1 22 16.92z"/>"#,
            IconId::PhoneOff => r#"<path d="M10.68 13.31a16 16 0 0 0 3.41 2.6l1.27-1.27a2 2 0 0 1 2.11-.45 12.84 12.84 0 0 0 2.81.7 2 2 0 0 1 1.72 2v3a2 2 0 0 1-2.18 2 19.79 19.79 0 0 1-8.63-3.07 19.42 19.42 0 0 1-3.33-2.67m-2.67-3.34a19.79 19.79 0 0 1-3.07-8.63A2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72 12.84 12.84 0 0 0 .7 2.81 2 2 0 0 1-.45 2.11L8.09 9.91"/><line x1="22" x2="2" y1="2" y2="22"/>"#,
            IconId::Video => r#"<path d="m16 13 5.223 3.482a.5.5 0 0 0 .777-.416V7.87a.5.5 0 0 0-.752-.432L16 10.5"/><rect x="2" y="6" width="14" height="12" rx="2.5"/>"#,
            IconId::Smartphone => r#"<rect width="14" height="20" x="5" y="2" rx="2" ry="2"/><path d="M12 18h.01"/>"#,
            IconId::Upload => r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" x2="12" y1="3" y2="15"/>"#,
            IconId::Lock => r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#,
            IconId::Heart => r#"<path d="M12 21.35l-1.45-1.32C5.4 15.36 2 12.28 2 8.5 2 5.42 4.42 3 7.5 3c1.74 0 3.41.81 4.5 2.09C13.09 3.81 14.76 3 16.5 3 19.58 3 22 5.42 22 8.5c0 3.78-3.4 6.86-8.55 11.54L12 21.35z"/>"#,
            IconId::Star => r#"<polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2"/>"#,
            IconId::Languages => r#"<path d="m5 8 6 6"/><path d="m4 14 6-6 2-3"/><path d="M2 5h12"/><path d="M7 2h1"/><path d="m22 22-5-10-5 10"/><path d="M14 18h6"/>"#,
            IconId::ArrowLeftRight => r#"<path d="M8 3 4 7l4 4"/><path d="M4 7h16"/><path d="m16 21 4-4-4-4"/><path d="M20 17H4"/>"#,
            IconId::MapPin => r#"<path d="M20 10c0 4.993-5.539 10.193-7.399 11.799a1 1 0 0 1-1.202 0C9.539 20.193 4 14.993 4 10a8 8 0 0 1 16 0"/><circle cx="12" cy="10" r="3"/>"#,
            IconId::Users => r#"<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>"#,
            IconId::Map => r#"<path d="M14.106 5.553a2 2 0 0 0 1.788 0l3.659-1.83A1 1 0 0 1 21 4.619v12.764a1 1 0 0 1-.553.894l-4.553 2.277a2 2 0 0 1-1.788 0l-4.212-2.106a2 2 0 0 0-1.788 0l-3.659 1.83A1 1 0 0 1 3 19.381V6.618a1 1 0 0 1 .553-.894l4.553-2.277a2 2 0 0 1 1.788 0z"/><path d="M15 5.764v15"/><path d="M9 3.236v15"/>"#,
            IconId::LogoGemini => r#"<path d="M11.04 19.32Q12 21.51 12 24q0-2.49.93-4.68.96-2.19 2.58-3.81t3.81-2.55Q21.51 12 24 12q-2.49 0-4.68-.93a12.3 12.3 0 0 1-3.81-2.58 12.3 12.3 0 0 1-2.58-3.81Q12 2.49 12 0q0 2.49-.96 4.68-.93 2.19-2.55 3.81a12.3 12.3 0 0 1-3.81 2.58Q2.49 12 0 12q2.49 0 4.68.96 2.19.93 3.81 2.55t2.55 3.81"/>"#,
            IconId::LogoAntigravity => r#"<path d="M12 2.8C9.6 2.8 8.2 5.4 7.1 9.2C6.0 13.0 4.8 17.5 2.4 19.8C1.7 20.5 2.2 21.3 3.2 21.2C5.2 20.9 7.1 18.2 8.7 15.2C9.8 13.2 10.9 12.5 12 12.5C13.1 12.5 14.2 13.2 15.3 15.2C16.9 18.2 18.8 20.9 20.8 21.2C21.8 21.3 22.3 20.5 21.6 19.8C19.2 17.5 18.0 13.0 16.9 9.2C15.8 5.4 14.4 2.8 12 2.8Z"/>"#,
            IconId::LogoOpenAi => r#"<path d="M239.184 106.203a64.716 64.716 0 0 0-5.576-53.103C219.452 28.459 191 15.784 163.213 21.74A65.586 65.586 0 0 0 52.096 45.22a64.716 64.716 0 0 0-43.23 31.36c-14.31 24.602-11.061 55.634 8.033 76.74a64.665 64.665 0 0 0 5.525 53.102c14.174 24.65 42.644 37.324 70.446 31.36a64.72 64.72 0 0 0 48.754 21.744c28.481.025 53.714-18.361 62.414-45.481a64.767 64.767 0 0 0 43.229-31.36c14.137-24.558 10.875-55.423-8.083-76.483Zm-97.56 136.338a48.397 48.397 0 0 1-31.105-11.255l1.535-.87 51.67-29.825a8.595 8.595 0 0 0 4.247-7.367v-72.85l21.845 12.636c.218.111.37.32.409.563v60.367c-.056 26.818-21.783 48.545-48.601 48.601Zm-104.466-44.61a48.345 48.345 0 0 1-5.781-32.589l1.534.921 51.722 29.826a8.339 8.339 0 0 0 8.441 0l63.181-36.425v25.221a.87.87 0 0 1-.358.665l-52.335 30.184c-23.257 13.398-52.97 5.431-66.404-17.803ZM23.549 85.38a48.499 48.499 0 0 1 25.58-21.333v61.39a8.288 8.288 0 0 0 4.195 7.316l62.874 36.272-21.845 12.636a.819.819 0 0 1-.767 0L41.353 151.53c-23.211-13.454-31.171-43.144-17.804-66.405v.256Zm179.466 41.695-63.08-36.63L161.73 77.86a.819.819 0 0 1 .768 0l52.233 30.184a48.6 48.6 0 0 1-7.316 87.635v-61.391a8.544 8.544 0 0 0-4.4-7.213Zm21.742-32.69-1.535-.922-51.619-30.081a8.39 8.39 0 0 0-8.492 0L99.98 99.808V74.587a.716.716 0 0 1 .307-.665l52.233-30.133a48.652 48.652 0 0 1 72.236 50.391v.205ZM88.061 139.097l-21.845-12.585a.87.87 0 0 1-.41-.614V65.685a48.652 48.652 0 0 1 79.757-37.346l-1.535.87-51.67 29.825a8.595 8.595 0 0 0-4.246 7.367l-.051 72.697Zm11.868-25.58 28.138-16.217 28.188 16.218v32.434l-28.086 16.218-28.188-16.218-.052-32.434Z"/>"#,
            IconId::LogoClaude => r#"<path d="M52.4285 162.873L98.7844 136.879L99.5485 134.602L98.7844 133.334H96.4921L88.7237 132.862L62.2346 132.153L39.3113 131.207L17.0249 130.026L11.4214 128.844L6.2 121.873L6.7094 118.447L11.4214 115.257L18.171 115.847L33.0711 116.911L55.485 118.447L71.6586 119.392L95.728 121.873H99.5485L100.058 120.337L98.7844 119.392L97.7656 118.447L74.5877 102.732L49.4995 86.1905L36.3823 76.62L29.3779 71.7757L25.8121 67.2858L24.2839 57.3608L30.6515 50.2716L39.3113 50.8623L41.4763 51.4531L50.2636 58.1879L68.9842 72.7209L93.4357 90.6804L97.0015 93.6343L98.4374 92.6652L98.6571 91.9801L97.0015 89.2625L83.757 65.2772L69.621 40.8192L63.2534 30.6579L61.5978 24.632C60.9565 22.1032 60.579 20.0111 60.579 17.4246L67.8381 7.49965L71.9133 6.19995L81.7193 7.49965L85.7946 11.0443L91.9074 24.9865L101.714 46.8451L116.996 76.62L121.453 85.4816L123.873 93.6343L124.764 96.1155H126.292V94.6976L127.566 77.9197L129.858 57.3608L132.15 30.8942L132.915 23.4505L136.608 14.4708L143.994 9.62643L149.725 12.344L154.437 19.0788L153.8 23.4505L150.998 41.6463L145.522 70.1215L141.957 89.2625H143.994L146.414 86.7813L156.093 74.0206L172.266 53.698L179.398 45.6635L187.803 36.802L193.152 32.5484H203.34L210.726 43.6549L207.415 55.1159L196.972 68.3492L188.312 79.5739L175.896 96.2095L168.191 109.585L168.882 110.689L170.738 110.53L198.755 104.504L213.91 101.787L231.994 98.7149L240.144 102.496L241.036 106.395L237.852 114.311L218.495 119.037L195.826 123.645L162.07 131.592L161.696 131.893L162.137 132.547L177.36 133.925L183.855 134.279H199.774L229.447 136.524L237.215 141.605L241.8 147.867L241.036 152.711L229.065 158.737L213.019 154.956L175.45 145.977L162.587 142.787H160.805V143.85L171.502 154.366L191.242 172.089L215.82 195.011L217.094 200.682L213.91 205.172L210.599 204.699L188.949 188.394L180.544 181.069L161.696 165.118H160.422V166.772L164.752 173.152L187.803 207.771L188.949 218.405L187.294 221.832L181.308 223.959L174.813 222.777L161.187 203.754L147.305 182.486L136.098 163.345L134.745 164.2L128.075 235.42L125.019 239.082L117.887 241.8L111.902 237.31L108.718 229.984L111.902 215.452L115.722 196.547L118.779 181.541L121.58 162.873L123.291 156.636L123.14 156.219L121.773 156.449L107.699 175.752L86.304 204.699L69.3663 222.777L65.291 224.431L58.2867 220.768L58.9235 214.27L62.8713 208.48L86.304 178.705L100.44 160.155L109.551 149.507L109.462 147.967L108.959 147.924L46.6977 188.512L35.6182 189.93L30.7788 185.44L31.4156 178.115L33.7079 175.752L52.4285 162.873Z"/>"#,
            IconId::LogoOpenCode => r#"<path d="M180 240H60V120H180V240Z" opacity="0.32"/><path d="M180 60H60V240H180V60ZM240 300H0V0H240V300Z"/>"#,
            IconId::LogoZCode => r#"<path d="M2.45 3.5H12.45L11.25 5.15C10.95 5.55 10.55 5.75 10.05 5.75H2.45Z"/><path d="M14.0 3.5H22.0L10.0 20.5H2.0Z"/><path d="M13.95 18.25H21.55V20.5H11.55L12.75 18.85C13.05 18.45 13.45 18.25 13.95 18.25Z"/>"#,
            IconId::LogoGitHub => r#"<path fill-rule="evenodd" d="M8 0c4.42 0 8 3.58 8 8a8.013 8.013 0 0 1-5.45 7.59c-.4.08-.55-.17-.55-.38 0-.27.01-1.13.01-2.2 0-.75-.25-1.23-.54-1.48 1.78-.2 3.65-.88 3.65-3.95 0-.88-.31-1.59-.82-2.15.08-.2.36-1.02-.08-2.12 0 0-.67-.22-2.2.82-.64-.18-1.32-.27-2-.27-.68 0-1.36.09-2 .27-1.53-1.03-2.2-.82-2.2-.82-.44 1.1-.16 1.92-.08 2.12-.51.56-.82 1.28-.82 2.15 0 3.06 1.86 3.75 3.64 3.95-.23.2-.44.55-.51 1.07-.46.21-1.61.55-2.33-.66-.15-.24-.6-.83-1.23-.82-.67.01-.27.38.01.53.34.19.73.9.82 1.13.16.45.68 1.31 2.69.94 0 .67.01 1.3.01 1.49 0 .21-.15.45-.55.38A7.995 7.995 0 0 1 0 8c0-4.42 3.58-8 8-8Z"/>"#,
            IconId::LogoOpenBot | IconId::LogoGmail => "",
        };

        if let Some(vb) = pure_fill_viewbox {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vb}" fill="{c}" stroke="none">{body}</svg>"#,
                vb = vb,
                c = color_hex,
                body = body
            )
        } else if filled {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="{c}" stroke="{c}" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#,
                c = color_hex,
                body = body
            )
        } else {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="{c}" stroke-width="{sw}" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#,
                c = color_hex,
                sw = stroke_width,
                body = body
            )
        }
    }
}

/// Returns `(badge_label, hex_color)` for DeskNotch's file-shelf extension icons (`PDF`, `DOC`, `XLS`, etc.).
pub fn file_badge_style(ext: &str, is_dir: bool) -> (&'static str, &'static str) {
    if is_dir {
        return ("DIR", "#F59E0B");
    }
    match ext.to_ascii_lowercase().trim_start_matches('.') {
        "pdf" => ("PDF", "#EF4444"),
        "doc" | "docx" | "rtf" | "odt" => ("DOC", "#3B82F6"),
        "xls" | "xlsx" | "csv" | "ods" => ("XLS", "#22C55E"),
        "ppt" | "pptx" | "odp" => ("PPT", "#F97316"),
        "zip" | "rar" | "7z" | "tar" | "gz" => ("ZIP", "#EAB308"),
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" => ("AUD", "#EC4899"),
        "mp4" | "mkv" | "mov" | "avi" | "webm" => ("VID", "#6366F1"),
        "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "json" | "toml" | "html" | "css" | "md"
        | "c" | "cpp" | "h" | "go" => ("CODE", "#A855F7"),
        "exe" | "msi" | "bat" | "cmd" | "ps1" => ("APP", "#14B8A6"),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" => ("IMG", "#38BDF8"),
        _ => ("FILE", "#94A3B8"),
    }
}
