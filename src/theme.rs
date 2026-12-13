
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThemeMode { Auto, Light, Dark }
impl ThemeMode {
    pub fn parse(v: &str) -> Option<Self> { match v { "auto" => Some(Self::Auto), "light" => Some(Self::Light), "dark" => Some(Self::Dark), _ => None } }
    pub fn as_str(&self) -> &'static str { match self { Self::Auto => "auto", Self::Light => "light", Self::Dark => "dark" } }
    pub fn next(&self) -> Self { match self { Self::Auto => Self::Light, Self::Light => Self::Dark, Self::Dark => Self::Auto } }
}
pub const BRAND_COLOR: &str = "#C15F3C";
#[derive(Clone, Debug)]
pub struct Theme { pub mode: ThemeMode, pub primary: Option<String>, pub gray: Option<String>, pub dark: Option<String>, pub background: Option<String>, pub dim_secondary: bool, pub inverse_button: bool }
pub fn theme_for(mode: ThemeMode) -> Theme {
    match mode {
        ThemeMode::Auto => Theme { mode, primary: None, gray: None, dark: None, background: None, dim_secondary: true, inverse_button: true },
        ThemeMode::Light => Theme { mode, primary: Some("#18181b".into()), gray: Some("#52525b".into()), dark: Some("#ffffff".into()), background: Some("#ffffff".into()), dim_secondary: false, inverse_button: false },
        ThemeMode::Dark => Theme { mode, primary: Some("#ffffff".into()), gray: Some("#a1a1aa".into()), dark: Some("#18181b".into()), background: Some("#18181b".into()), dim_secondary: false, inverse_button: false },
    }
}
