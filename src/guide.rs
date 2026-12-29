use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};

pub const MAX_STEPS: usize = 500;
pub const MAX_NOTE: usize = 140;
pub const MAX_TITLE: usize = 80;
const MAX_BYTES: usize = 1024 * 1024;
pub const SCALE: u32 = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guide {
    version: u8,
    pub title: String,
    pub steps: Vec<Step>,
}

impl Default for Guide {
    fn default() -> Self {
        Self {
            version: 1,
            title: "Untitled walkthrough".into(),
            steps: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub app: String,
    pub class: String,
    pub at: Relative,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<Control>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relative {
    pub x: u32,
    pub y: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub min: Relative,
    pub max: Relative,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Button,
    CheckBox,
    RadioButton,
    MenuItem,
    SplitButton,
    Tab,
    ComboBox,
    ListItem,
    Link,
}

impl Kind {
    pub fn permits_label(self) -> bool {
        matches!(
            self,
            Self::Button | Self::CheckBox | Self::RadioButton | Self::MenuItem | Self::SplitButton
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Button => "button",
            Self::CheckBox => "checkbox",
            Self::RadioButton => "radio button",
            Self::MenuItem => "menu item",
            Self::SplitButton => "split button",
            Self::Tab => "tab",
            Self::ComboBox => "combo box",
            Self::ListItem => "list item",
            Self::Link => "link",
        }
    }
}

fn plain(text: &str, limit: usize) -> bool {
    text.chars().count() <= limit
        && !text.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        })
}

pub fn safe_window(app: &str, class: &str) -> bool {
    plain(app, 128)
        && app.to_ascii_lowercase().ends_with(".exe")
        && app.len() > 4
        && !app.contains(['/', '\\', ':', '<', '>', '|', '?', '*', '"'])
        && !app.starts_with('.')
        && plain(class, 160)
        && !class.trim().is_empty()
        && !matches!(
            class,
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        )
}

pub fn safe_id(id: &str) -> bool {
    (1..=80).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !id.contains("..")
}

pub fn safe_label(text: &str) -> bool {
    plain(text, 40)
        && !text.trim().is_empty()
        && text
            .strip_suffix("...")
            .unwrap_or(text)
            .chars()
            .all(|c| c.is_alphanumeric() || " &+-_'()?!…".contains(c))
        && text.chars().filter(|c| c.is_numeric()).count() < 4
}

impl Step {
    pub fn caption(&self) -> String {
        if !self.note.trim().is_empty() {
            return self.note.clone();
        }
        match &self.control {
            Some(c) => match c.name.as_ref().or(c.id.as_ref()) {
                Some(label) => format!("Click {label}"),
                None => format!("Click the {}", c.kind.label()),
            },
            None => "Click the marked point".into(),
        }
    }

    fn valid(&self) -> bool {
        safe_window(&self.app, &self.class)
            && plain(&self.note, MAX_NOTE)
            && self.at.x <= SCALE
            && self.at.y <= SCALE
            && self.control.as_ref().is_none_or(|c| {
                (c.id.is_some() || c.name.is_some())
                    && c.id.as_deref().is_none_or(safe_id)
                    && c.name
                        .as_deref()
                        .is_none_or(|s| c.kind.permits_label() && safe_label(s))
                    && c.max.x <= SCALE
                    && c.max.y <= SCALE
                    && (c.min.x..=c.max.x).contains(&self.at.x)
                    && (c.min.y..=c.max.y).contains(&self.at.y)
            })
    }
}

impl Guide {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "Unsupported Ghost file version.");
        ensure!(
            plain(&self.title, MAX_TITLE) && !self.title.trim().is_empty(),
            "Give the walkthrough a short, single-line title."
        );
        ensure!(
            (1..=MAX_STEPS).contains(&self.steps.len()),
            "A walkthrough must have 1–{MAX_STEPS} steps."
        );
        for (index, step) in self.steps.iter().enumerate() {
            ensure!(
                step.valid(),
                "Invalid target or prompt at step {}.",
                index + 1
            );
        }
        Ok(())
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() <= MAX_BYTES,
            "Ghost files may not exceed 1 MiB."
        );
        let guide: Self = serde_json::from_slice(bytes).map_err(|e| {
            anyhow::anyhow!(
                "Invalid Ghost data at line {}, column {}.",
                e.line(),
                e.column()
            )
        })?;
        guide.validate()?;
        Ok(guide)
    }

    pub fn load(path: &Path) -> Result<Self> {
        check_extension(path)?;
        ensure!(path.is_file(), "Choose a regular .ghost file.");
        let mut bytes = Vec::new();
        File::open(path)
            .context("Cannot open the walkthrough")?
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        Self::decode(&bytes)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        check_extension(path)?;
        let bytes = serde_json::to_vec(self)?;
        ensure!(
            bytes.len() <= MAX_BYTES,
            "Ghost files may not exceed 1 MiB."
        );
        let pending = path.with_added_extension(format!("{}.pending", std::process::id()));
        let mut file = File::create_new(&pending).context("Cannot create a new staging file")?;
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&pending, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(pending);
        }
        result.context("Cannot save the walkthrough")
    }
}

fn check_extension(path: &Path) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("ghost")),
        "Choose a file with a .ghost extension."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn guide() -> Guide {
        Guide {
            steps: vec![Step {
                app: "Example.exe".into(),
                class: "ExampleFrame".into(),
                at: Relative {
                    x: 360000,
                    y: 80000,
                },
                control: Some(Control {
                    kind: Kind::Button,
                    id: Some("btn_save".into()),
                    name: Some("Save".into()),
                    min: Relative {
                        x: 350000,
                        y: 50000,
                    },
                    max: Relative {
                        x: 370000,
                        y: 90000,
                    },
                }),
                note: "Save your changes".into(),
            }],
            ..Guide::default()
        }
    }

    #[test]
    fn round_trip_preserves_order_prompts_and_point_only_targets() {
        let mut original = guide();
        let mut point = original.steps[0].clone();
        point.control = None;
        point.note.clear();
        original.steps.insert(0, point);
        let bytes = serde_json::to_vec(&original).unwrap();
        assert!(bytes.len() < 500);
        assert_eq!(Guide::decode(&bytes).unwrap(), original);
    }

    #[test]
    fn invalid_edits_do_not_replace_a_saved_guide() {
        let file = format!(".ghost-save-test-{}.ghost", std::process::id());
        let path = Path::new(&file);
        drop(File::create_new(path).unwrap());
        let original = guide();
        original.save(path).unwrap();
        let mut invalid = original.clone();
        invalid.title.clear();
        assert!(invalid.save(path).is_err());
        let loaded = Guide::load(path);
        fs::remove_file(path).unwrap();
        assert_eq!(loaded.unwrap(), original);
    }

    #[test]
    fn rejects_commands_bad_versions_unsafe_targets_and_malformed_coordinates() {
        let base = serde_json::to_value(guide()).unwrap();
        for (path, invalid) in [
            ("/version", json!(2)),
            ("/title", json!("Copy\u{202e}exe")),
            ("/steps", json!([])),
            ("/steps/0/app", json!("..\\some\\program.exe")),
            ("/steps/0/at/x", json!(1000001)),
            ("/steps/0/at/y", json!(-1)),
            ("/steps/0/control/kind", json!("edit")),
            ("/steps/0/control/name", json!("someone@example.org")),
            ("/steps/0/control/max/x", json!(300000)),
        ] {
            let mut data = base.clone();
            *data.pointer_mut(path).unwrap() = invalid;
            assert!(
                Guide::decode(&serde_json::to_vec(&data).unwrap()).is_err(),
                "{path}"
            );
        }
        let mut data = base;
        data["steps"][0]["command"] = json!("launch");
        assert!(Guide::decode(&serde_json::to_vec(&data).unwrap()).is_err());
        assert!(Guide::decode(&vec![b' '; MAX_BYTES + 1]).is_err());
        let mut many = guide();
        many.steps.resize(MAX_STEPS + 1, many.steps[0].clone());
        assert!(many.validate().is_err());
    }

    #[test]
    fn labels_are_not_permitted_for_content_or_value_controls() {
        let mut data = guide();
        let c = data.steps[0].control.as_mut().unwrap();
        c.kind = Kind::ListItem;
        assert!(data.validate().is_err());
        for text in [
            "",
            "42\nEnter",
            "PIN 1234",
            "https://example.org",
            "a@b",
            "x\\y",
        ] {
            assert!(!safe_label(text));
        }
    }
}
