// Generated from `ui/tokens.slint` by build.rs. The Slint file remains the
// single source of truth; startup no longer parses it at runtime.
include!(concat!(env!("OUT_DIR"), "/tokens_generated.rs"));

#[derive(Default)]
pub struct Tokens;

impl Tokens {
    pub fn load() -> Self {
        Self
    }

    pub fn color(&self, name: &str, dark: bool) -> u32 {
        color_token(name, dark)
    }

    pub fn px(&self, name: &str) -> f32 {
        length_token(name)
    }

    pub fn string(&self, name: &str) -> &'static str {
        string_token(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_tokens_from_slint_source() {
        let tokens = Tokens::load();
        assert_ne!(tokens.color("app", false), 0xFF00FF);
        assert!(tokens.px("sidebar-width") >= 248.0);
        assert_eq!(tokens.px("missing-token"), 0.0);
    }
}
