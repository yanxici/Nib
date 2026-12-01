use std::collections::HashMap;

const TOKENS: &str = include_str!("../../../ui/tokens.slint");

pub struct Tokens {
    light: HashMap<String, u32>,
    dark: HashMap<String, u32>,
    lengths: HashMap<String, f32>,
}

impl Tokens {
    pub fn load() -> Self {
        let mut light = HashMap::new();
        let mut dark = HashMap::new();
        let mut lengths = HashMap::new();

        for line in TOKENS.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("out property <color> ") {
                let Some((name, expression)) = rest.split_once(':') else {
                    continue;
                };
                let name = name.trim().to_string();
                let expression = expression.trim().trim_end_matches(';');
                if let Some((dark_value, light_value)) = expression.split_once(':') {
                    let dark_value = dark_value
                        .split_whitespace()
                        .last()
                        .and_then(parse_hex)
                        .unwrap_or(0xFF00FF);
                    let light_value = light_value
                        .split_whitespace()
                        .next()
                        .and_then(parse_hex)
                        .unwrap_or(0xFF00FF);
                    dark.insert(name.clone(), dark_value);
                    light.insert(name, light_value);
                } else if let Some(value) = parse_hex(expression) {
                    light.insert(name.clone(), value);
                    dark.insert(name, value);
                }
            } else if let Some(rest) = line.strip_prefix("out property <length> ") {
                let Some((name, expression)) = rest.split_once(':') else {
                    continue;
                };
                let expression = expression.trim().trim_end_matches(';');
                if let Some(value) = expression.strip_suffix("px").and_then(|v| v.parse().ok()) {
                    lengths.insert(name.trim().to_string(), value);
                }
            }
        }

        Self {
            light,
            dark,
            lengths,
        }
    }

    pub fn color(&self, name: &str, dark: bool) -> u32 {
        let table = if dark { &self.dark } else { &self.light };
        *table.get(name).unwrap_or(&0xFF00FF)
    }

    pub fn px(&self, name: &str) -> f32 {
        *self.lengths.get(name).unwrap_or(&0.0)
    }
}

fn parse_hex(value: &str) -> Option<u32> {
    let digits = value.trim().strip_prefix('#')?;
    match digits.len() {
        6 => u32::from_str_radix(digits, 16).ok(),
        8 => u32::from_str_radix(&digits[..6], 16).ok(),
        _ => None,
    }
}
