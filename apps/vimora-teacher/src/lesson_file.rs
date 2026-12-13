//! Portable lesson definitions. Import never executes a lesson.
use crate::net::TestSpec;
use serde::{Deserialize, Serialize};
use vimora_ui::i18n::tr;

pub const MAX_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    tag = "kind",
    content = "data",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Definition {
    Poll(Poll),
    Test(TestSpec),
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Poll {
    pub poll_kind: u8,
    pub question: String,
    pub options: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: String,
    version: u32,
    definition: Definition,
}

fn text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 16_384
}

impl Definition {
    pub fn validate(&self) -> Result<(), String> {
        let valid = match self {
            Self::Poll(p) => {
                p.poll_kind <= 3
                    && (p.poll_kind == 3 || text(&p.question))
                    && p.question.len() <= 16_384
                    && p.options.len() <= 6
                    && (p.poll_kind != 0
                        || (p.options.len() >= 2 && p.options.iter().all(|s| text(s))))
                    && p.options.iter().all(|s| s.len() <= 16_384)
            }
            Self::Test(t) => {
                text(&t.def.title)
                    && t.def.minutes <= 1440
                    && !t.def.questions.is_empty()
                    && t.def.questions.len() <= 200
                    && t.correct.len() == t.def.questions.len()
                    && t.def.questions.iter().zip(&t.correct).all(|(q, answer)| {
                        text(&q.text)
                            && text(answer)
                            && q.options.len() <= 6
                            && (q.options.is_empty()
                                || (q.options.len() >= 2
                                    && q.options.iter().all(|s| text(s))
                                    && answer.parse::<usize>().is_ok_and(|i| i < q.options.len())))
                    })
            }
        };
        if valid {
            Ok(())
        } else {
            Err(tr("Topshiriq fayli noto'g'ri").into())
        }
    }

    pub fn encode(&self) -> Result<String, String> {
        self.validate()?;
        let json = serde_json::to_string_pretty(&Document {
            format: "classroom-lesson".into(),
            version: 1,
            definition: self.clone(),
        })
        .map_err(|e| format!("{}: {e}", tr("Topshiriq JSON xatosi")))?;
        if json.len() as u64 > MAX_BYTES {
            return Err(tr("Topshiriq fayli juda katta").into());
        }
        Ok(json)
    }

    pub fn decode(bytes: &[u8], test: bool) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_BYTES {
            return Err(tr("Topshiriq fayli juda katta").into());
        }
        let value: serde_json::Value = serde_json::from_slice(bytes)
            .map_err(|e| format!("{}: {e}", tr("Topshiriq JSON xatosi")))?;
        let definition = if value.get("format").is_some() {
            let doc: Document = serde_json::from_value(value)
                .map_err(|e| format!("{}: {e}", tr("Topshiriq JSON xatosi")))?;
            if doc.format != "classroom-lesson" || doc.version != 1 {
                return Err(tr("Topshiriq formati yoki versiyasi noma'lum").into());
            }
            doc.definition
        } else if test && value.get("def").is_some() && value.get("correct").is_some() {
            Definition::Test(
                serde_json::from_value(value)
                    .map_err(|e| format!("{}: {e}", tr("Topshiriq JSON xatosi")))?,
            )
        } else {
            return Err(tr("Topshiriq formati yoki versiyasi noma'lum").into());
        };
        if matches!(definition, Self::Test(_)) != test {
            return Err(tr("Topshiriq turi mos emas").into());
        }
        definition.validate()?;
        Ok(definition)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample_test() -> TestSpec {
        TestSpec {
            def: vimora_core::TestDef {
                title: "Example".into(),
                minutes: 7,
                shuffle: true,
                questions: vec![vimora_core::TestQuestion {
                    text: "Question?".into(),
                    options: vec!["A".into(), "B".into()],
                }],
                ..Default::default()
            },
            correct: vec!["1".into()],
        }
    }

    #[test]
    fn test_and_legacy_roundtrip_preserve_answers() {
        let test = sample_test();
        let definition = Definition::Test(test.clone());
        let json = definition.encode().unwrap();
        assert!(Definition::decode(json.as_bytes(), true).unwrap() == definition);
        let legacy = serde_json::to_vec(&test).unwrap();
        assert!(Definition::decode(&legacy, true).unwrap() == definition);
        assert!(Definition::decode(&legacy, false).is_err());
    }

    #[test]
    fn rejects_invalid_answers_and_minute_boundaries() {
        let mut test = sample_test();
        for minutes in [0, 7, 1440] {
            test.def.minutes = minutes;
            assert!(Definition::Test(test.clone()).validate().is_ok());
        }
        test.def.minutes = 1441;
        assert!(Definition::Test(test.clone()).validate().is_err());
        test.def.minutes = 7;
        test.correct[0] = "2".into();
        assert!(Definition::Test(test.clone()).validate().is_err());
        test.correct.clear();
        assert!(Definition::Test(test).validate().is_err());
    }

    #[test]
    fn rejects_corrupt_and_future_documents() {
        let definition = Definition::Test(sample_test());
        let mut value: serde_json::Value =
            serde_json::from_str(&definition.encode().unwrap()).unwrap();
        value["version"] = 2.into();
        assert!(Definition::decode(&serde_json::to_vec(&value).unwrap(), true).is_err());
        assert!(Definition::decode(b"{broken", true).is_err());
    }

    #[test]
    fn poll_roundtrip_and_type_check() {
        let p = Definition::Poll(Poll {
            poll_kind: 0,
            question: "Q?".into(),
            options: vec!["A".into(), "B".into()],
        });
        let json = p.encode().unwrap();
        assert!(Definition::decode(json.as_bytes(), false).unwrap() == p);
        assert!(Definition::decode(json.as_bytes(), true).is_err());
        assert!(Definition::decode(b"{}", false).is_err());
        assert!(Definition::decode(&vec![b' '; MAX_BYTES as usize + 1], false).is_err());
    }
}
