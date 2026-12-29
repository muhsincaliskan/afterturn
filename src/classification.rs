use crate::memory::{Error, Outcome};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const MAX_SCOPE_LENGTH: usize = 500;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NoteRole {
    #[default]
    Note,
    Skill,
    Instruction,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Classification {
    pub role: NoteRole,
    /// For an instruction, the repository or repository-relative directory it applies to.
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
    /// For a skill, existing note paths in this project that supply reference material.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<String>,
}

impl Classification {
    pub fn prepare(&mut self) -> Outcome<()> {
        if self.role != NoteRole::Skill && !self.references.is_empty() {
            return Err(Error::Invalid(
                "Only skills can have reference notes.".into(),
            ));
        }
        if let Some(scope) = &mut self.scope {
            if self.role != NoteRole::Instruction {
                return Err(Error::Invalid(
                    "Only instructions can specify a scope.".into(),
                ));
            }
            *scope = scope.trim().to_owned();
            validate_scope(scope)?;
        }
        let mut seen = HashSet::new();
        self.references.retain(|path| seen.insert(path.clone()));
        Ok(())
    }

    pub fn references_for(&self, owner_path: &str) -> Outcome<&[String]> {
        if self.references.iter().any(|path| path == owner_path) {
            return Err(Error::Invalid("A skill cannot reference itself.".into()));
        }
        Ok(&self.references)
    }
}

fn validate_scope(scope: &str) -> Outcome<()> {
    if scope.is_empty()
        || scope.chars().count() > MAX_SCOPE_LENGTH
        || scope.chars().any(char::is_control)
    {
        return Err(Error::Invalid(format!(
            "Instruction scope must be one line of 1–{MAX_SCOPE_LENGTH} characters."
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_skill_keeps_reference_order_and_rejects_self_reference() -> Outcome<()> {
        let mut skill: Classification = serde_json::from_value(json!({
            "role": "skill",
            "references": ["notes/b.md", "notes/a.md", "notes/b.md"]
        }))
        .unwrap();
        skill.prepare()?;
        assert_eq!(
            skill.references_for("notes/owner.md")?,
            ["notes/b.md", "notes/a.md"]
        );
        assert!(skill.references_for("notes/a.md").is_err());
        Ok(())
    }

    #[test]
    fn metadata_fields_only_apply_to_their_declared_roles() -> Outcome<()> {
        for value in [
            json!({"role": "note", "scope": "src"}),
            json!({"role": "instruction", "references": ["notes/a.md"]}),
            json!({"role": "instruction", "scope": " "}),
        ] {
            let mut item: Classification = serde_json::from_value(value).unwrap();
            assert!(item.prepare().is_err());
        }
        let mut item: Classification =
            serde_json::from_value(json!({"role": "instruction", "scope": " repo/apps/api "}))
                .unwrap();
        item.prepare()?;
        assert_eq!(
            serde_json::to_value(item).unwrap(),
            json!({"role": "instruction", "scope": "repo/apps/api"})
        );
        Ok(())
    }
}
