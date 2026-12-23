use ttf_core::{Error as CoreError, Result};

/// Inputs needed to build one agent Job manifest.
#[derive(Debug, Clone)]
pub struct JobSpec {
    pub namespace: String,
    pub name: String,
    pub image: String,
    pub ticket_body: String,
    pub base_sha: String,
}

pub fn validate_namespace(namespace: &str) -> Result<()> {
    if namespace.is_empty() || namespace.len() > 63 {
        return Err(CoreError::invalid("namespace must be 1 to 63 characters"));
    }
    if !namespace
        .chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
    {
        return Err(CoreError::invalid(
            "namespace may only use lowercase letters, digits and dashes",
        ));
    }
    Ok(())
}

pub fn job_name(ticket_id: &str) -> Result<String> {
    let cleaned: String = ticket_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        return Err(CoreError::invalid("ticket id is empty"));
    }
    Ok(format!("ttf-{trimmed}"))
}

/// Build the Job manifest YAML for one ticket. The ticket text rides in a
/// ConfigMap that the Job mounts, per the boundary contract.
pub fn job_manifest(spec: &JobSpec) -> Result<String> {
    validate_namespace(&spec.namespace)?;
    if spec.image.is_empty() {
        return Err(CoreError::invalid("agent image is empty"));
    }
    let name = job_name(&spec.name)?;
    Ok(format!(
        "apiVersion: batch/v1\n\
kind: Job\n\
metadata:\n\
  name: {name}\n\
  namespace: {namespace}\n\
spec:\n\
  template:\n\
    spec:\n\
      containers:\n\
      - name: agent\n\
        image: {image}\n\
        env:\n\
        - name: BASE_SHA\n\
          value: \"{base_sha}\"\n\
        volumeMounts:\n\
        - name: ticket\n\
          mountPath: /ticket\n\
          readOnly: true\n\
      - name: collector\n\
        image: {image}\n\
      volumes:\n\
      - name: ticket\n\
        configMap:\n\
          name: {name}-ticket\n\
      restartPolicy: Never\n",
        name = name,
        namespace = spec.namespace,
        image = spec.image,
        base_sha = spec.base_sha,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> JobSpec {
        JobSpec {
            namespace: "ttf-test".to_string(),
            name: "ABC-123".to_string(),
            image: "example/agent:latest".to_string(),
            ticket_body: "Do the thing".to_string(),
            base_sha: "abc123".to_string(),
        }
    }

    #[test]
    fn manifest_names_agent_and_collector() {
        let manifest = job_manifest(&spec()).expect("build manifest");
        assert!(manifest.contains("name: ttf-abc-123"));
        assert!(manifest.contains("- name: agent"));
        assert!(manifest.contains("- name: collector"));
        assert!(manifest.contains("namespace: ttf-test"));
    }

    #[test]
    fn bad_namespace_is_rejected() {
        let mut bad = spec();
        bad.namespace = "Bad_Name".to_string();
        assert!(job_manifest(&bad).is_err());
    }
}
