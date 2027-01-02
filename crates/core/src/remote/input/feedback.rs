//! Sticky per-kind execution results, scoped to one viewer generation.
use serde_json::Value;

#[derive(Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct InputFeedback {
    pub failures: std::collections::BTreeMap<&'static str, String>,
    pub confirmed: bool,
}
impl InputFeedback {
    pub(crate) fn update(&mut self, value: &Value) -> bool {
        if value["action"] != "input" {
            return false;
        }
        let kind = match value["type"].as_str() {
            Some("move") => "move",
            Some("button") => "button",
            Some("wheel") => "wheel",
            Some("key") => "key",
            Some("text") => "text",
            Some("release") => "release",
            _ => return false,
        };
        if value["skipped"] == true || value["ignored"] == true {
            return false;
        }
        if let Some(error) = value["error"].as_str().filter(|error| !error.is_empty()) {
            let error = if error.len() <= 80 && error.starts_with("remote_input_") {
                error
            } else {
                "remote_input_unavailable"
            };
            if self.failures.get(kind).is_some_and(|v| v == error) {
                return false;
            }
            self.failures.insert(kind, error.into());
            return true;
        }
        if value["done"] != true {
            return false;
        }
        let recovered = self.failures.remove(kind).is_some();
        if value["type"] == "release" {
            return recovered;
        }
        let first = !std::mem::replace(&mut self.confirmed, true);
        first || recovered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn failed_input_remains_visible_until_the_same_kind_succeeds() {
        let mut state = InputFeedback::default();
        assert!(state.update(&json!({
            "action":"input", "type":"button", "done":true, "error":"remote_input_denied"
        })));
        assert_eq!(state.failures["button"], "remote_input_denied");
        assert!(!state.update(&json!({"action":"input", "type":"release", "done":true})));
        assert!(state.update(&json!({"action":"input","type":"release","done":true,"error":"remote_input_unavailable"})));
        assert!(state.update(&json!({"action":"input","type":"release","done":true})));
        assert!(!state.confirmed);
        assert!(!state.update(&json!({"action":"input","type":"key","done":true,"skipped":true})));
        assert!(
            !state.update(&json!({"action":"input", "type":"button", "done":true, "ignored":true}))
        );
        assert!(!state.update(&json!({"action":"video.stats", "done":true})));
        assert!(state.update(&json!({"action":"input","type":"key","done":true})));
        assert!(!state.update(&json!({"action":"input","type":"move","done":true})));
        assert_eq!(state.failures["button"], "remote_input_denied");
        assert!(state.update(&json!({"action":"input", "type":"button", "done":true})));
        assert!(state.failures.is_empty());
    }
}
