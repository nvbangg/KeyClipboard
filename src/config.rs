use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

pub const DEFAULT_PRESET_NAME: &str = "Default";
pub const HISTORY_LIMIT_OPTIONS: [usize; 5] = [50, 100, 200, 500, 1000];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineOption {
    None = 0,
    RemoveEmptyLines = 1,
    RemoveLineBreaks = 2,
}

impl LineOption {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::RemoveEmptyLines,
            2 => Self::RemoveLineBreaks,
            _ => Self::None,
        }
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseOption {
    None = 0,
    Uppercase = 1,
    Lowercase = 2,
    TitleCase = 3,
    SentenceCase = 4,
}

impl CaseOption {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Uppercase,
            2 => Self::Lowercase,
            3 => Self::TitleCase,
            4 => Self::SentenceCase,
            _ => Self::None,
        }
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeparatorOption {
    None = 0,
    Space = 1,
    Underscore = 2,
    Hyphen = 3,
    RemoveSpaces = 4,
}

impl SeparatorOption {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Space,
            2 => Self::Underscore,
            3 => Self::Hyphen,
            4 => Self::RemoveSpaces,
            _ => Self::None,
        }
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatOptions {
    pub remove_accents: bool,
    pub remove_special: bool,
    pub line_option: LineOption,
    pub case_option: CaseOption,
    pub separator_option: SeparatorOption,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            remove_accents: true,
            remove_special: true,
            line_option: LineOption::None,
            case_option: CaseOption::TitleCase,
            separator_option: SeparatorOption::RemoveSpaces,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvancedSettings {
    pub monitor_delay: u64,
    pub paste_delay: u64,
    pub restore_delay: u64,
    pub enter_delay: u64,
    pub tab_delay: u64,
    pub enter_count: u32,
    pub tab_count: u32,
}

impl Default for AdvancedSettings {
    fn default() -> Self {
        Self {
            monitor_delay: 100,
            paste_delay: 50,
            restore_delay: 100,
            enter_delay: 50,
            tab_delay: 50,
            enter_count: 1,
            tab_count: 1,
        }
    }
}

impl AdvancedSettings {
    pub fn validate(&self) -> Result<(), String> {
        let delays = [
            self.monitor_delay,
            self.paste_delay,
            self.restore_delay,
            self.enter_delay,
            self.tab_delay,
        ];
        if delays.iter().any(|&d| d > 5000) {
            return Err("Delays must be 0-5000 ms".to_string());
        }
        if self.enter_count > 10 || self.tab_count > 10 {
            return Err("Enter/Tab count must be 0-10".to_string());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub first_run: bool,
    pub replace_win_clip: bool,
    pub auto_start: bool,
    pub show_copied: bool,
    pub history_limit: usize,
    pub preset_list: Vec<String>,
    pub current_preset: String,
    pub presets: BTreeMap<String, FormatOptions>,
    pub advanced: AdvancedSettings,
}

impl Default for AppConfig {
    fn default() -> Self {
        let mut presets = BTreeMap::new();
        presets.insert(DEFAULT_PRESET_NAME.to_string(), FormatOptions::default());
        Self {
            first_run: true,
            replace_win_clip: true,
            auto_start: true,
            show_copied: false,
            history_limit: 100,
            preset_list: vec![DEFAULT_PRESET_NAME.to_string()],
            current_preset: DEFAULT_PRESET_NAME.to_string(),
            presets,
            advanced: AdvancedSettings::default(),
        }
    }
}

impl AppConfig {
    pub fn current_format(&self) -> FormatOptions {
        self.presets
            .get(&self.current_preset)
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_current_format(&mut self, options: FormatOptions) {
        self.presets.insert(self.current_preset.clone(), options);
    }

    pub fn history_limit_index(&self) -> usize {
        HISTORY_LIMIT_OPTIONS
            .iter()
            .position(|&v| v == self.history_limit)
            .unwrap_or(1)
    }

    pub fn set_history_limit_by_index(&mut self, idx: usize) {
        self.history_limit = HISTORY_LIMIT_OPTIONS.get(idx).copied().unwrap_or(100);
    }

    pub fn create_preset(&mut self, raw_name: &str) -> Result<String, String> {
        let name = raw_name.trim();
        if name.is_empty() {
            return Err("Please enter a preset name".to_string());
        }
        if name.contains([',', '[', ']', '\r', '\n']) {
            return Err("Preset name cannot contain ',', '[', or ']'".to_string());
        }
        if self.preset_list.iter().any(|p| p == name) {
            return Err(format!("Preset '{name}' already exists"));
        }

        let name = name.to_string();
        self.preset_list.push(name.clone());
        self.presets.entry(name.clone()).or_default();
        self.current_preset = name.clone();
        Ok(name)
    }

    pub fn delete_preset(&mut self, name: &str) -> Result<(), String> {
        if name == DEFAULT_PRESET_NAME {
            return Err("Cannot delete the Default preset".to_string());
        }
        self.preset_list.retain(|p| p != name);
        self.presets.remove(name);
        if self.preset_list.is_empty() {
            self.preset_list.push(DEFAULT_PRESET_NAME.to_string());
            self.presets
                .entry(DEFAULT_PRESET_NAME.to_string())
                .or_default();
        }
        self.current_preset = DEFAULT_PRESET_NAME.to_string();
        Ok(())
    }

    pub fn select_preset(&mut self, name: &str) -> bool {
        if self.preset_list.iter().any(|p| p == name) {
            self.current_preset = name.to_string();
            self.presets.entry(self.current_preset.clone()).or_default();
            true
        } else {
            false
        }
    }

    pub fn switch_next_preset(&mut self) -> Option<String> {
        if self.preset_list.len() < 2 {
            return None;
        }
        let current_idx = self
            .preset_list
            .iter()
            .position(|p| p == &self.current_preset)
            .unwrap_or(0);
        let next_idx = (current_idx + 1) % self.preset_list.len();
        let next = self.preset_list[next_idx].clone();
        self.current_preset = next.clone();
        self.presets.entry(next.clone()).or_default();
        Some(next)
    }

    pub fn load_from_file(path: &Path) -> io::Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(path)?;
        Ok(Self::parse_ini(&content))
    }

    pub fn save_to_file(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, self.to_ini())
    }

    pub fn parse_ini(content: &str) -> Self {
        let mut sections: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut current_section = String::new();

        for raw_line in content.lines() {
            let line = raw_line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') && line.len() >= 2 {
                current_section = line[1..line.len() - 1].trim().to_string();
                sections.entry(current_section.clone()).or_default();
            } else if let Some((k, v)) = line.split_once('=') {
                sections
                    .entry(current_section.clone())
                    .or_default()
                    .insert(k.trim().to_string(), v.trim().to_string());
            }
        }

        let get = |sec: &str, key: &str| -> Option<&str> {
            sections.get(sec)?.get(key).map(String::as_str)
        };
        let get_bool = |sec: &str, key: &str, default: bool| -> bool {
            get(sec, key).map_or(default, |v| v == "1")
        };
        let get_u64 = |sec: &str, key: &str, default: u64| -> u64 {
            get(sec, key)
                .and_then(|v| v.parse().ok())
                .unwrap_or(default)
        };
        let get_u32 = |sec: &str, key: &str, default: u32| -> u32 {
            get(sec, key)
                .and_then(|v| v.parse().ok())
                .unwrap_or(default)
        };
        let get_u8 = |sec: &str, key: &str, default: u8| -> u8 {
            get(sec, key)
                .and_then(|v| v.parse().ok())
                .unwrap_or(default)
        };

        let mut cfg = Self::default();
        cfg.first_run = get_bool("AppSettings", "firstRun", cfg.first_run);
        cfg.replace_win_clip = get_bool("AppSettings", "replaceWinClip", cfg.replace_win_clip);
        cfg.auto_start = get_bool("AppSettings", "autoStart", cfg.auto_start);
        cfg.show_copied = get_bool("AppSettings", "showCopied", cfg.show_copied);
        cfg.history_limit = get("AppSettings", "historyLimit")
            .and_then(|v| v.parse().ok())
            .filter(|&v| v > 0)
            .unwrap_or(cfg.history_limit);

        let mut preset_list: Vec<String> = get("Presets", "PresetList")
            .map(|s| {
                s.split(',')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_else(|| vec![DEFAULT_PRESET_NAME.to_string()]);
        if preset_list.is_empty() {
            preset_list.push(DEFAULT_PRESET_NAME.to_string());
        }

        let mut current_preset = get("Presets", "CurrentPreset")
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| preset_list[0].clone());
        if !preset_list.contains(&current_preset) {
            current_preset = preset_list[0].clone();
        }

        cfg.preset_list = preset_list;
        cfg.current_preset = current_preset;
        cfg.presets.clear();

        let default_fmt = FormatOptions::default();
        for preset_name in &cfg.preset_list {
            let sec = format!("Preset_{preset_name}");
            let opts = FormatOptions {
                remove_accents: get_bool(&sec, "removeAccentsEnabled", default_fmt.remove_accents),
                remove_special: get_bool(&sec, "removeSpecialEnabled", default_fmt.remove_special),
                line_option: LineOption::from_u8(get_u8(
                    &sec,
                    "lineOption",
                    default_fmt.line_option.as_u8(),
                )),
                case_option: CaseOption::from_u8(get_u8(
                    &sec,
                    "caseOption",
                    default_fmt.case_option.as_u8(),
                )),
                separator_option: SeparatorOption::from_u8(get_u8(
                    &sec,
                    "separatorOption",
                    default_fmt.separator_option.as_u8(),
                )),
            };
            cfg.presets.insert(preset_name.clone(), opts);
        }

        cfg.advanced = AdvancedSettings {
            monitor_delay: get_u64(
                "AdvancedSettings",
                "monitorDelay",
                cfg.advanced.monitor_delay,
            ),
            paste_delay: get_u64("AdvancedSettings", "pasteDelay", cfg.advanced.paste_delay),
            restore_delay: get_u64(
                "AdvancedSettings",
                "restoreDelay",
                cfg.advanced.restore_delay,
            ),
            enter_delay: get_u64("AdvancedSettings", "enterDelay", cfg.advanced.enter_delay),
            tab_delay: get_u64("AdvancedSettings", "tabDelay", cfg.advanced.tab_delay),
            enter_count: get_u32("AdvancedSettings", "enterCount", cfg.advanced.enter_count),
            tab_count: get_u32("AdvancedSettings", "tabCount", cfg.advanced.tab_count),
        };

        cfg
    }

    pub fn to_ini(&self) -> String {
        let mut out = String::new();
        let b = |v: bool| if v { "1" } else { "0" };

        out.push_str("[AppSettings]\r\n");
        out.push_str(&format!("replaceWinClip={}\r\n", b(self.replace_win_clip)));
        out.push_str(&format!("autoStart={}\r\n", b(self.auto_start)));
        out.push_str(&format!("showCopied={}\r\n", b(self.show_copied)));
        out.push_str(&format!("historyLimit={}\r\n", self.history_limit));
        out.push_str(&format!("firstRun={}\r\n", b(self.first_run)));

        out.push_str("[Presets]\r\n");
        out.push_str(&format!("PresetList={}\r\n", self.preset_list.join(",")));
        out.push_str(&format!("CurrentPreset={}\r\n", self.current_preset));

        for name in &self.preset_list {
            let opts = self.presets.get(name).cloned().unwrap_or_default();
            out.push_str(&format!("[Preset_{name}]\r\n"));
            out.push_str(&format!(
                "removeAccentsEnabled={}\r\n",
                b(opts.remove_accents)
            ));
            out.push_str(&format!(
                "removeSpecialEnabled={}\r\n",
                b(opts.remove_special)
            ));
            out.push_str(&format!("lineOption={}\r\n", opts.line_option.as_u8()));
            out.push_str(&format!("caseOption={}\r\n", opts.case_option.as_u8()));
            out.push_str(&format!(
                "separatorOption={}\r\n",
                opts.separator_option.as_u8()
            ));
        }

        out.push_str("[AdvancedSettings]\r\n");
        out.push_str(&format!("monitorDelay={}\r\n", self.advanced.monitor_delay));
        out.push_str(&format!("pasteDelay={}\r\n", self.advanced.paste_delay));
        out.push_str(&format!("restoreDelay={}\r\n", self.advanced.restore_delay));
        out.push_str(&format!("enterDelay={}\r\n", self.advanced.enter_delay));
        out.push_str(&format!("tabDelay={}\r\n", self.advanced.tab_delay));
        out.push_str(&format!("enterCount={}\r\n", self.advanced.enter_count));
        out.push_str(&format!("tabCount={}\r\n", self.advanced.tab_count));

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_AHK_INI: &str = "\
[AppSettings]
replaceWinClip=0
autoStart=1
showCopied=0
historyLimit=200
firstRun=0
[Preset_Default]
removeAccentsEnabled=0
removeSpecialEnabled=0
lineOption=0
caseOption=2
separatorOption=4
[Preset_Slug]
removeAccentsEnabled=1
removeSpecialEnabled=1
lineOption=2
caseOption=2
separatorOption=3
[AdvancedSettings]
monitorDelay=120
pasteDelay=60
restoreDelay=150
enterDelay=40
tabDelay=30
enterCount=2
tabCount=3
[Presets]
PresetList=Default,Slug
CurrentPreset=Slug
";

    #[test]
    fn parse_and_roundtrip_ahk_settings_ini() {
        let cfg = AppConfig::parse_ini(SAMPLE_AHK_INI);
        assert!(!cfg.first_run);
        assert!(!cfg.replace_win_clip);
        assert!(cfg.auto_start);
        assert!(!cfg.show_copied);
        assert_eq!(cfg.history_limit, 200);
        assert_eq!(cfg.preset_list, vec!["Default", "Slug"]);
        assert_eq!(cfg.current_preset, "Slug");

        let slug = cfg.current_format();
        assert!(slug.remove_accents);
        assert!(slug.remove_special);
        assert_eq!(slug.line_option, LineOption::RemoveLineBreaks);
        assert_eq!(slug.case_option, CaseOption::Lowercase);
        assert_eq!(slug.separator_option, SeparatorOption::Hyphen);

        assert_eq!(cfg.advanced.monitor_delay, 120);
        assert_eq!(cfg.advanced.enter_count, 2);
        assert_eq!(cfg.advanced.tab_count, 3);

        let serialized = cfg.to_ini();
        let reparsed = AppConfig::parse_ini(&serialized);
        assert_eq!(cfg, reparsed);
    }

    #[test]
    fn preset_crud_and_cycle() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.switch_next_preset(), None);

        assert!(cfg.create_preset("").is_err());
        assert!(cfg.create_preset("Default").is_err());
        assert!(cfg.create_preset("Bad,Name").is_err());

        assert_eq!(cfg.create_preset("Work").unwrap(), "Work");
        assert_eq!(cfg.current_preset, "Work");
        assert_eq!(cfg.switch_next_preset(), Some("Default".to_string()));
        assert_eq!(cfg.switch_next_preset(), Some("Work".to_string()));

        assert!(cfg.delete_preset("Default").is_err());
        assert!(cfg.delete_preset("Work").is_ok());
        assert_eq!(cfg.preset_list, vec!["Default"]);
        assert_eq!(cfg.current_preset, "Default");
    }

    #[test]
    fn advanced_settings_validation() {
        let mut adv = AdvancedSettings::default();
        assert!(adv.validate().is_ok());

        adv.paste_delay = 5001;
        assert!(adv.validate().is_err());

        adv.paste_delay = 5000;
        adv.tab_count = 11;
        assert!(adv.validate().is_err());

        adv.tab_count = 10;
        assert!(adv.validate().is_ok());
    }
}
