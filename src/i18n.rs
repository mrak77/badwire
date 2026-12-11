use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

pub struct Translator {
    pub current_lang: String,
    pub languages: Vec<String>,
    strings: HashMap<String, String>,
}

impl Translator {
    pub fn load() -> Self {
        let (languages, mut by_lang) = Self::scan_locales();
        let saved = Self::saved_language();
        let lang = saved
            .filter(|l| languages.iter().any(|x| x == l))
            .or_else(|| {
                if languages.iter().any(|l| l == "en") {
                    Some("en".to_string())
                } else {
                    languages.first().cloned()
                }
            })
            .unwrap_or_else(|| "en".into());
        let strings = by_lang.remove(&lang).unwrap_or_default();
        Self {
            current_lang: lang,
            languages,
            strings,
        }
    }

    pub fn set_language(&mut self, lang: &str) -> bool {
        if !self.languages.iter().any(|l| l == lang) {
            return false;
        }
        let loaded = if let Some(dir) = locales_dir() {
            fs::read_to_string(dir.join(format!("{}.json", lang)))
                .ok()
                .and_then(|d| serde_json::from_str(&d).ok())
                .or_else(|| embedded_locale(lang))
        } else {
            embedded_locale(lang)
        };
        match loaded {
            Some(map) => {
                self.strings = map;
                self.current_lang = lang.to_string();
                Self::save_language(lang);
                true
            }
            None => false,
        }
    }

    pub fn t(&self, key: &str) -> String {
        self.strings
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_string())
    }

    pub fn t_with(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut s = self.t(key);
        for (k, v) in args {
            s = s.replace(&format!("{{{}}}", k), v);
        }
        s
    }

    #[cfg(test)]
    pub fn from_map(lang: &str, strings: HashMap<String, String>) -> Self {
        Self {
            current_lang: lang.into(),
            languages: vec![lang.into()],
            strings,
        }
    }

    fn scan_locales() -> (Vec<String>, HashMap<String, HashMap<String, String>>) {
        let mut map: HashMap<String, HashMap<String, String>> = HashMap::new();
        if let Some(dir) = locales_dir() {
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|s| s.to_str()) == Some("json") {
                        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                            if let Ok(data) = fs::read_to_string(&path) {
                                if let Ok(m) =
                                    serde_json::from_str::<HashMap<String, String>>(&data)
                                {
                                    map.insert(stem.to_string(), m);
                                }
                            }
                        }
                    }
                }
            }
        }
        for lang in ["en", "ru"] {
            map.entry(lang.to_string())
                .or_insert_with(|| embedded_locale(lang).unwrap_or_default());
        }
        let mut languages: Vec<String> = map.keys().cloned().collect();
        languages.sort();
        (languages, map)
    }

    fn saved_language() -> Option<String> {
        let path = dirs::config_dir()?.join("badwire").join("lang");
        fs::read_to_string(path).ok().map(|s| s.trim().to_string())
    }

    fn save_language(lang: &str) {
        if let Some(dir) = dirs::config_dir() {
            let p = dir.join("badwire");
            let _ = fs::create_dir_all(&p);
            let _ = fs::write(p.join("lang"), lang);
        }
    }
}

fn locales_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let c = parent.join("locales");
            if c.is_dir() {
                return Some(c);
            }
        }
    }
    for base in ["locales", "/usr/share/badwire/locales"] {
        let c = PathBuf::from(base);
        if c.is_dir() {
            return Some(c);
        }
    }
    None
}

fn embedded_locale(lang: &str) -> Option<HashMap<String, String>> {
    let data = match lang {
        "en" => include_str!("../locales/en.json"),
        "ru" => include_str!("../locales/ru.json"),
        _ => return None,
    };
    serde_json::from_str(data).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_substitution() {
        let mut m = HashMap::new();
        m.insert("greet".into(), "Hello, {name}!".into());
        let tr = Translator::from_map("en", m);
        assert_eq!(tr.t_with("greet", &[("name", "World")]), "Hello, World!");
    }

    #[test]
    fn template_multiple_args() {
        let mut m = HashMap::new();
        m.insert("msg".into(), "{a} + {b} = {c}".into());
        let tr = Translator::from_map("en", m);
        assert_eq!(
            tr.t_with("msg", &[("a", "1"), ("b", "2"), ("c", "3")]),
            "1 + 2 = 3"
        );
    }

    #[test]
    fn missing_key_falls_back() {
        let tr = Translator::from_map("en", HashMap::new());
        assert_eq!(tr.t("no.such.key"), "no.such.key");
    }

    #[test]
    fn embedded_locales_parse() {
        assert!(embedded_locale("en").is_some());
        assert!(embedded_locale("ru").is_some());
        assert!(embedded_locale("xx").is_none());
    }

    #[test]
    fn ru_and_en_have_same_keys() {
        let en = embedded_locale("en").unwrap();
        let ru = embedded_locale("ru").unwrap();
        for k in en.keys() {
            assert!(ru.contains_key(k), "ru.json missing key: {}", k);
        }
    }
}
