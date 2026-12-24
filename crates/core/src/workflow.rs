use crate::ports::WorkflowStep;
use serde_yaml::Value;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedWorkflow {
    pub steps: Vec<WorkflowStep>,
    pub check_command: String,
    pub setup_command: String,
    pub timeout_secs: u64,
    pub unused: Vec<String>,
}

pub fn default_timeout_secs() -> u64 {
    1800
}

fn parse_timeout(value: &Value) -> Result<u64, String> {
    let s = match value {
        Value::String(s) => s.trim(),
        _ => return Err("tiny-factory.yaml timeout must look like 30m, 90s or 1h.".into()),
    };
    let lower = s.to_ascii_lowercase();
    let (num, mult) = if let Some(n) = lower.strip_suffix('s') {
        (n, 1u64)
    } else if let Some(n) = lower.strip_suffix('m') {
        (n, 60u64)
    } else if let Some(n) = lower.strip_suffix('h') {
        (n, 3600u64)
    } else {
        return Err("tiny-factory.yaml timeout must look like 30m, 90s or 1h.".into());
    };
    let n = num.trim();
    if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
        return Err("tiny-factory.yaml timeout must look like 30m, 90s or 1h.".into());
    }
    let n: u64 = n
        .parse()
        .map_err(|_| "tiny-factory.yaml timeout must look like 30m, 90s or 1h.".to_string())?;
    if n == 0 {
        return Err("tiny-factory.yaml timeout must be at least 1s.".into());
    }
    let secs = n.saturating_mul(mult);
    if secs > 24 * 3600 {
        return Err("tiny-factory.yaml timeout cannot be longer than 24h.".into());
    }
    Ok(secs)
}

fn finish_builtin(check: String, setup: String, timeout: u64, unused: Vec<String>) -> ParsedWorkflow {
    let mut steps = builtin_steps();
    steps.push(check_step());
    ParsedWorkflow {
        steps,
        check_command: check,
        setup_command: setup,
        timeout_secs: timeout,
        unused,
    }
}

fn builtin_steps() -> Vec<WorkflowStep> {
    vec![
        WorkflowStep {
            key: "s0".into(),
            name: "Plan".into(),
            read_only: true,
            do_text: "Read the ticket and repository, decide build, question or no_pr, and return the plan.".into(),
            state: "pending".into(),
            ..Default::default()
        },
        WorkflowStep {
            key: "s1".into(),
            name: "Implement".into(),
            read_only: false,
            do_text: "Implement the plan with the smallest complete change, run the whole test suite, and report what you changed and tested.".into(),
            state: "pending".into(),
            ..Default::default()
        },
    ]
}

fn check_step() -> WorkflowStep {
    WorkflowStep {
        key: "check".into(),
        name: "Check".into(),
        read_only: false,
        do_text: String::new(),
        state: "pending".into(),
        ..Default::default()
    }
}

pub fn parse_tiny_factory(text: &str) -> Result<ParsedWorkflow, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(finish_builtin(String::new(), String::new(), default_timeout_secs(), Vec::new()));
    }
    let root: Value = serde_yaml::from_str(trimmed).map_err(|e| {
        let line = e.to_string();
        let first = line.lines().next().unwrap_or("it is not valid YAML");
        format!("tiny-factory.yaml is not valid YAML: {}.", first.trim().trim_end_matches('.'))
    })?;
    let map = match &root {
        Value::Null => {
            return Ok(finish_builtin(String::new(), String::new(), default_timeout_secs(), Vec::new()));
        }
        Value::Mapping(m) => m,
        _ => return Err("tiny-factory.yaml must be a mapping.".into()),
    };
    let mut unused = Vec::new();
    for key in map.keys() {
        let k = match key.as_str() {
            Some(k) => k,
            None => return Err("tiny-factory.yaml top-level keys must be strings.".into()),
        };
        match k {
            "check" | "workflow" | "timeout" | "setup" => {}
            "image" => {
                if !unused.iter().any(|u| u == "image") {
                    unused.push("image".to_string());
                }
            }
            other => {
                return Err(format!(
                    "tiny-factory.yaml has an unknown key '{}'.",
                    other
                ));
            }
        }
    }
    let check_command = match map.get(Value::String("check".into())) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return Err("tiny-factory.yaml check must be a string.".into()),
    };
    let setup_command = match map.get(Value::String("setup".into())) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return Err("tiny-factory.yaml setup must be a string.".into()),
    };
    let timeout_secs = match map.get(Value::String("timeout".into())) {
        None | Some(Value::Null) => default_timeout_secs(),
        Some(v) => parse_timeout(v)?,
    };
    let workflow = map.get(Value::String("workflow".into()));
    let mut steps = match workflow {
        None => builtin_steps(),
        Some(Value::Null) => return Err("tiny-factory.yaml workflow must be a list of steps.".into()),
        Some(Value::Sequence(items)) => {
            if items.is_empty() {
                return Err("tiny-factory.yaml workflow must have at least one step.".into());
            }
            if items.len() > 8 {
                return Err("tiny-factory.yaml workflow has more than 8 steps.".into());
            }
            let mut out = Vec::new();
            for (i, item) in items.iter().enumerate() {
                let n = i + 1;
                let (name, read_only, do_text) = match item {
                    Value::String(s) => {
                        let text = s.trim().to_string();
                        let name: String = text.chars().take(40).collect();
                        (name.trim_end().to_string(), false, text)
                    }
                    Value::Mapping(m) => {
                        for key in m.keys() {
                            let k = key.as_str().unwrap_or("");
                            if !matches!(k, "name" | "read_only" | "do") {
                                return Err(format!(
                                    "tiny-factory.yaml step {} has an unknown field '{}'.",
                                    n, k
                                ));
                            }
                        }
                        let name = match m.get(Value::String("name".into())) {
                            Some(Value::String(s)) => s.trim().to_string(),
                            Some(_) => return Err(format!("tiny-factory.yaml step {} name must be a string.", n)),
                            None => String::new(),
                        };
                        let read_only = match m.get(Value::String("read_only".into())) {
                            None | Some(Value::Null) => false,
                            Some(Value::Bool(b)) => *b,
                            Some(_) => return Err(format!("tiny-factory.yaml step {} read_only must be true or false.", n)),
                        };
                        let do_text = match m.get(Value::String("do".into())) {
                            Some(Value::String(s)) => s.trim().to_string(),
                            Some(_) => return Err(format!("tiny-factory.yaml step {} do must be a string.", n)),
                            None => String::new(),
                        };
                        (name, read_only, do_text)
                    }
                    _ => return Err(format!("tiny-factory.yaml step {} must be a string or mapping.", n)),
                };
                if name.is_empty() {
                    return Err(format!("tiny-factory.yaml step {} needs a name.", n));
                }
                if name.chars().count() > 40 {
                    return Err(format!("tiny-factory.yaml step {} name is longer than 40 characters.", n));
                }
                if do_text.is_empty() {
                    return Err(format!("tiny-factory.yaml step {} needs do text.", n));
                }
                if do_text.chars().count() > 4000 {
                    return Err(format!("tiny-factory.yaml step {} do is longer than 4000 characters.", n));
                }
                out.push(WorkflowStep {
                    key: format!("s{}", i),
                    name,
                    read_only,
                    do_text,
                    state: "pending".into(),
                    started_at: 0,
                    ended_at: 0,
                    summary: String::new(),
                });
            }
            if out.last().is_some_and(|s| s.read_only) {
                return Err("tiny-factory.yaml last workflow step cannot be read_only.".into());
            }
            out
        }
        Some(_) => return Err("tiny-factory.yaml workflow must be a list of steps.".into()),
    };
    steps.push(check_step());
    Ok(ParsedWorkflow {
        steps,
        check_command,
        setup_command,
        timeout_secs,
        unused,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SettingsWorkflowStep {
    pub name: String,
    pub read_only: bool,
    #[serde(rename = "do")]
    pub do_text: String,
}

pub fn settings_workflow(text: &str) -> (Vec<SettingsWorkflowStep>, String, Vec<String>) {
    match parse_tiny_factory(text) {
        Ok(parsed) => {
            let steps = parsed
                .steps
                .into_iter()
                .filter(|s| s.key != "check")
                .map(|s| SettingsWorkflowStep {
                    name: s.name,
                    read_only: s.read_only,
                    do_text: s.do_text,
                })
                .collect();
            (steps, String::new(), parsed.unused)
        }
        Err(e) => (Vec::new(), e, Vec::new()),
    }
}

pub fn parse_yaml_check(text: &str) -> Result<Option<String>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let root: Value = serde_yaml::from_str(trimmed).map_err(|e| {
        let line = e.to_string();
        let first = line.lines().next().unwrap_or("it is not valid YAML");
        format!("tiny-factory.yaml is not valid YAML: {}.", first.trim().trim_end_matches('.'))
    })?;
    if root.is_null() {
        return Ok(None);
    }
    let Some(map) = root.as_mapping() else {
        return Err("tiny-factory.yaml must be a mapping.".into());
    };
    for key in map.keys() {
        let k = key.as_str().unwrap_or("");
        if !matches!(k, "check" | "workflow" | "timeout" | "setup" | "image") {
            return Err(format!("tiny-factory.yaml has an unknown key '{}'.", k));
        }
    }
    match map.get(Value::String("check".into())) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() { Ok(None) } else { Ok(Some(t.to_string())) }
        }
        Some(_) => Err("tiny-factory.yaml check must be a string.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_builtin_limits_unknown_keys_timeout_setup_image_and_live_file() {
        let empty = parse_tiny_factory("").unwrap();
        assert_eq!(empty.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["Plan", "Implement", "Check"]);
        assert!(empty.steps[0].read_only);
        assert!(!empty.steps[1].read_only);
        assert_eq!(empty.steps[2].key, "check");
        assert_eq!(empty.timeout_secs, 1800);

        let live = "image: python:3.12-slim\nsetup: \"true\"\ncheck: python3 -m unittest\ntimeout: 30m\nworkflow:\n  - Check that the ticket is true today and needs a code change\n  - Reproduce the problem with a failing test\n  - Make the smallest fix\n  - Run the check and list anything you couldn't test\n";
        let parsed = parse_tiny_factory(live).unwrap();
        assert_eq!(parsed.check_command, "python3 -m unittest");
        assert_eq!(parsed.setup_command, "true");
        assert_eq!(parsed.timeout_secs, 1800);
        assert_eq!(parsed.unused, vec!["image"]);
        let names: Vec<_> = parsed.steps.iter().filter(|s| s.key != "check").map(|s| s.name.as_str()).collect();
        assert_eq!(names.len(), 4);
        assert!(names[0].starts_with("Check that the ticket is true today"));
        assert!(names[0].chars().count() <= 40);
        assert_eq!(parsed.steps[0].do_text, "Check that the ticket is true today and needs a code change");
        assert!(!parsed.steps[0].read_only);
        let (steps, error, unused) = settings_workflow(live);
        assert!(error.is_empty());
        assert_eq!(steps.len(), 4);
        assert_eq!(unused, vec!["image"]);

        assert!(parse_tiny_factory("workflow: nope\n").is_err());
        let err = parse_tiny_factory("workflow:\n  - name: One\n    do: x\n  - name: Two\n    read_only: true\n    do: y\n").unwrap_err();
        assert!(err.contains("last workflow step cannot be read_only"), "{err}");
        let err = parse_tiny_factory("workflow:\n").unwrap_err();
        assert!(err.contains("must be a list"), "{err}");
        let err = parse_tiny_factory("workflow: []\n").unwrap_err();
        assert!(err.contains("at least one step"), "{err}");
        let err = parse_tiny_factory("workflow:\n  - [a]\n").unwrap_err();
        assert!(err.contains("string or mapping"), "{err}");
        let long_name = "x".repeat(41);
        let err = parse_tiny_factory(&format!("workflow:\n  - name: {long_name}\n    do: x\n")).unwrap_err();
        assert!(err.contains("longer than 40"), "{err}");
        let long_do = "x".repeat(4001);
        let err = parse_tiny_factory(&format!("workflow:\n  - name: A\n    do: {long_do}\n")).unwrap_err();
        assert!(err.contains("longer than 4000"), "{err}");
        let nine = format!("workflow:\n{}", "  - A\n".repeat(9));
        let err = parse_tiny_factory(&nine).unwrap_err();
        assert!(err.contains("more than 8"), "{err}");
        let err = parse_tiny_factory("mystery: 1\n").unwrap_err();
        assert!(err.contains("unknown key 'mystery'"), "{err}");
        assert_eq!(parse_tiny_factory("timeout: 24h").unwrap().timeout_secs, 86400);
        let err = parse_tiny_factory("timeout: 86401s\n").unwrap_err();
        assert!(err.contains("longer than 24h"), "{err}");
        let err = parse_tiny_factory("timeout: soon\n").unwrap_err();
        assert!(err.contains("30m"), "{err}");
        let err = parse_tiny_factory("setup: [1]\n").unwrap_err();
        assert!(err.contains("setup must be a string"), "{err}");
        let err = parse_tiny_factory("check: [1]\n").unwrap_err();
        assert!(err.contains("check must be a string"), "{err}");
        let err = parse_tiny_factory("check: [\n").unwrap_err();
        assert!(err.contains("not valid YAML"), "{err}");
        assert_eq!(parse_tiny_factory("timeout: 90s\n").unwrap().timeout_secs, 90);
        assert_eq!(parse_tiny_factory("timeout: 1h\n").unwrap().timeout_secs, 3600);
    }
}
