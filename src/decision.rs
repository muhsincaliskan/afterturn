use crate::memory::{Error, Outcome};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const MAX_SOURCE_LENGTH: usize = 2048;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum DecisionStatus {
    Proposed,
    Accepted,
    Superseded,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    /// Leave unspecified if the decision's state is not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<DecisionStatus>,
    /// A source reference as display text. Include the Git revision when relevant.
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    /// Registered Afterturn project IDs related to this decision.
    #[serde(default)]
    related_projects: Vec<String>,
    /// Required for superseded decisions. Use the replacement's path in this project.
    #[serde(skip_serializing_if = "Option::is_none")]
    superseded_by: Option<String>,
}

impl Decision {
    pub fn prepare(&mut self, is_registered: impl Fn(&str) -> bool) -> Outcome<()> {
        if let Some(source) = &mut self.source {
            *source = source.trim().to_owned();
            if source.is_empty()
                || source.chars().count() > MAX_SOURCE_LENGTH
                || source.chars().any(char::is_control)
            {
                return Err(Error::Invalid(format!(
                    "Decision source must be one line of 1–{MAX_SOURCE_LENGTH} characters."
                )));
            }
        }
        if !self.related_projects.iter().all(|id| is_registered(id)) {
            return Err(Error::Invalid(
                "Related projects must use registered Afterturn project IDs.".into(),
            ));
        }
        let mut seen = HashSet::new();
        self.related_projects.retain(|id| seen.insert(id.clone()));
        Ok(())
    }

    pub fn source_mut(&mut self) -> Option<&mut String> {
        self.source.as_mut()
    }

    fn successor(&self) -> Outcome<Option<&str>> {
        match (self.status, self.superseded_by.as_deref()) {
            (Some(DecisionStatus::Superseded), Some(path)) => Ok(Some(path)),
            (Some(DecisionStatus::Superseded), None) => Err(Error::Invalid(
                "A superseded decision requires its successor's path.".into(),
            )),
            (_, Some(_)) => Err(Error::Invalid(
                "Only a superseded decision can specify a successor.".into(),
            )),
            (_, None) => Ok(None),
        }
    }
}

pub struct SuccessorChain {
    seen: HashSet<String>,
}

impl SuccessorChain {
    pub fn start(path: &str) -> Self {
        Self {
            seen: HashSet::from([path.to_owned()]),
        }
    }

    pub fn follow(&mut self, decision: Option<&Decision>) -> Outcome<Option<String>> {
        let Some(decision) = decision else {
            return Ok(None);
        };
        let Some(path) = decision.successor()? else {
            return Ok(None);
        };
        if !self.seen.insert(path.to_owned()) {
            return Err(Error::Invalid(
                "A decision cannot supersede itself or form a successor cycle.".into(),
            ));
        }
        Ok(Some(path.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserves_explicit_status_and_ordered_project_ids() -> Outcome<()> {
        let mut decision: Decision = serde_json::from_value(json!({
            "status": "accepted",
            "source": " docs/boundaries.md @ abc123 ",
            "related_projects": ["consumer-b", "consumer-a", "consumer-b"]
        }))
        .unwrap();
        decision.prepare(|id| matches!(id, "consumer-a" | "consumer-b"))?;
        assert_eq!(
            serde_json::to_value(decision).unwrap(),
            json!({
                "status": "accepted",
                "source": "docs/boundaries.md @ abc123",
                "related_projects": ["consumer-b", "consumer-a"]
            })
        );
        Ok(())
    }

    #[test]
    fn rejects_unregistered_projects_and_empty_sources() {
        let mut unknown_project: Decision = serde_json::from_value(json!({
            "related_projects": ["missing"]
        }))
        .unwrap();
        assert!(unknown_project.prepare(|_| false).is_err());
        let mut empty_source: Decision = serde_json::from_value(json!({ "source": " " })).unwrap();
        assert!(empty_source.prepare(|_| true).is_err());
    }

    #[test]
    fn only_superseded_decisions_require_a_successor() {
        for value in [
            json!({"status": "superseded"}),
            json!({"status": "accepted", "superseded_by": "decisions/next.md"}),
            json!({"status": "proposed", "superseded_by": "decisions/next.md"}),
            json!({"superseded_by": "decisions/next.md"}),
        ] {
            let decision: Decision = serde_json::from_value(value).unwrap();
            assert!(decision.successor().is_err());
        }
        let decision: Decision = serde_json::from_value(json!({"status": "proposed"})).unwrap();
        assert!(matches!(decision.successor(), Ok(None)));
    }

    #[test]
    fn successor_chain_rejects_self_links_and_indirect_cycles() -> Outcome<()> {
        let to_first: Decision = serde_json::from_value(json!({
            "status": "superseded", "superseded_by": "decisions/first.md"
        }))
        .unwrap();
        let to_second: Decision = serde_json::from_value(json!({
            "status": "superseded", "superseded_by": "decisions/second.md"
        }))
        .unwrap();
        let mut self_link = SuccessorChain::start("decisions/first.md");
        assert!(self_link.follow(Some(&to_first)).is_err());
        let mut chain = SuccessorChain::start("decisions/first.md");
        assert_eq!(
            chain.follow(Some(&to_second))?.as_deref(),
            Some("decisions/second.md")
        );
        assert!(chain.follow(Some(&to_first)).is_err());
        Ok(())
    }
}
