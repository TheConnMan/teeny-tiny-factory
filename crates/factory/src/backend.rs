use super::*;

pub(super) struct BackendAdapter {
    pub(super) engine: Arc<Engine>,
    pub(super) tx: broadcast::Sender<Event>,
}

impl BackendAdapter {
    pub(super) fn new(engine: Arc<Engine>) -> Arc<Self> {
        let (tx, _) = broadcast::channel(256);
        let adapter = Arc::new(Self { engine: engine.clone(), tx: tx.clone() });
        let mut tickets_rx = engine.subscribe_tickets();
        let mut output_rx = engine.subscribe_output();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    r = tickets_rx.recv() => {
                        match r {
                            Ok(list) => {
                                let vals: Vec<Value> = list.iter().map(|t| serde_json::to_value(t).unwrap_or(Value::Null)).collect();
                                let _ = tx.send(Event::TicketsChanged(vals));
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(_) => break,
                        }
                    }
                    r = output_rx.recv() => {
                        match r {
                            Ok(ev) => {
                                let line = serde_json::to_value(&ev.line).unwrap_or(Value::Null);
                                let _ = tx.send(Event::Output { ticket: ev.ticket as i64, line });
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(_) => break,
                        }
                    }
                }
            }
        });
        adapter
    }
}

fn engine_err(e: tf_core::EngineError) -> UserError {
    let mut err = UserError::new(e.error);
    err.fields = e.fields.into_iter().collect();
    err
}

#[async_trait]
impl Backend for BackendAdapter {
    fn record_action(&self, event: Value) {
        if self.engine.store().record_action(&event.to_string()).is_err() {
            eprintln!("factory: failed to persist action {event}");
        }
    }

    async fn state(&self) -> Value {
        let settings = self.engine.settings();
        json!({
            "tickets": self.engine.tickets(),
            "paused": self.engine.paused(),
            "sync_delayed": self.engine.store().get_meta("poll_error_count").parse::<u32>().unwrap_or(0) >= 3,
            "repo": settings.repo,
            "base_branch": settings.base_branch,
            "now": tf_core::engine::now_unix(),
        })
    }

    async fn settings(&self) -> Value {
        let _ = self.engine.refresh_base_branch().await;
        let mut v = serde_json::to_value(self.engine.settings()).unwrap_or_else(|_| json!({}));
        let workflow = self.engine.workflow_text().await;
        let (steps, error, unused) = tf_core::workflow::settings_workflow(&workflow);
        if let Some(obj) = v.as_object_mut() {
            obj.insert("workflow".into(), json!(workflow));
            obj.insert("workflow_steps".into(), json!(steps));
            obj.insert("workflow_error".into(), json!(error));
            obj.insert("workflow_unused".into(), json!(unused));
        }
        v
    }

    async fn save_settings(&self, fields: HashMap<String, String>) -> Result<(), UserError> {
        let cur = self.engine.settings();
        let get = |k: &str, fallback: String| fields.get(k).cloned().unwrap_or(fallback);
        let people = match fields.get("people") {
            Some(raw) => raw
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| {
                    let mut parts = l.splitn(2, ',');
                    Person {
                        github: parts.next().unwrap_or("").trim().to_string(),
                        chat: parts.next().unwrap_or("").trim().to_string(),
                    }
                })
                .collect(),
            None => cur.people.clone(),
        };
        let spend_limit_usd = match fields.get("spend_limit_usd") {
            Some(raw) => match raw.trim().parse::<f64>() {
                Ok(v) if v > 0.0 && v.is_finite() => v,
                _ => {
                    return Err(UserError::new("The spending limit must be above zero.")
                        .field("spend_limit_usd", "Enter an amount above zero."));
                }
            },
            None => cur.spend_limit_usd,
        };
        let max_concurrent = match fields.get("max_concurrent") {
            Some(raw) => match raw.trim().parse::<usize>() {
                Ok(v) if v > 0 => v,
                _ => {
                    return Err(UserError::new("At least one run must be allowed at once.")
                        .field("max_concurrent", "Enter a whole number of at least one."));
                }
            },
            None => cur.max_concurrent,
        };
        let update_prs = match fields.get("update_prs") {
            Some(raw) => match raw.trim() {
                "when_needed" | "always" => raw.trim().to_string(),
                _ => {
                    return Err(UserError::new(
                        "The update_prs setting must be when_needed or always.",
                    )
                    .field("update_prs", "Enter when_needed or always."));
                }
            },
            None => cur.update_prs.clone(),
        };
        let auto_ci = match fields.get("auto_ci") {
            Some(raw) => match raw.trim() {
                "true" => true,
                "false" => false,
                _ => {
                    return Err(UserError::new("The auto_ci setting must be true or false.")
                        .field("auto_ci", "Enter true or false."));
                }
            },
            None => cur.auto_ci,
        };
        let input = SettingsInput {
            repo: get("repo", cur.repo.clone()),
            label: get("label", cur.label.clone()),
            channel: get("channel", cur.channel.clone()),
            planner_model: get("planner_model", cur.planner_model.clone()),
            implementer_model: get("implementer_model", cur.implementer_model.clone()),
            spend_limit_usd,
            max_concurrent,
            people,
            update_prs,
            auto_ci,
        };
        self.engine.update_settings(input).await.map_err(engine_err)
    }

    async fn command(&self, command: &str, ticket: Option<i64>) -> Result<(), UserError> {
        let t = ticket.unwrap_or(0) as u64;
        let r = match command {
            "stop" => self.engine.stop(t).await,
            "retry" => self.engine.retry(t).await,
            "dismiss" => self.engine.dismiss(t).await,
            "run_ci" => self.engine.run_ci(t).await,
            "pause" => self.engine.pause().await,
            "resume" => self.engine.resume().await,
            other => {
                return Err(UserError::new(format!("Unknown command {other}.")));
            }
        };
        r.map_err(engine_err)
    }

    async fn dismiss(&self, tickets: Vec<u64>, undo: bool) -> Result<(), UserError> {
        self.engine.dismiss_many(&tickets, undo).await.map_err(engine_err)
    }

    async fn merge(&self, ticket: u64, sha: String, login: String) -> Result<Value, UserError> {
        self.engine
            .merge(ticket, &sha, &login)
            .await
            .map_err(engine_err)
    }

    async fn cancel_merge(&self, ticket: u64) -> Result<(), UserError> {
        self.engine.cancel_merge(ticket).await.map_err(engine_err)
    }

    async fn close_pr(&self, ticket: u64, sha: String, login: String) -> Result<(), UserError> {
        self.engine
            .close_pr(ticket, &sha, &login)
            .await
            .map_err(engine_err)
    }

    async fn reopen_pr(&self, ticket: u64, login: String) -> Result<(), UserError> {
        self.engine
            .reopen_pr(ticket, &login)
            .await
            .map_err(engine_err)
    }

    async fn answer(
        &self,
        ticket: u64,
        text: String,
        id: String,
        login: String,
    ) -> Result<(), UserError> {
        self.engine.answer(ticket, &text, &id, &login).await.map_err(engine_err)
    }

    async fn fix_conflict(&self, ticket: u64, sha: String) -> Result<(), UserError> {
        self.engine.fix_conflict(ticket, &sha).await.map_err(engine_err)
    }

    async fn message(
        &self,
        ticket: u64,
        text: String,
        id: String,
        login: String,
    ) -> Result<(), UserError> {
        self.engine
            .message(ticket, &text, &id, &login)
            .await
            .map_err(engine_err)
    }

    async fn output(&self, ticket: i64, after: i64) -> Vec<Value> {
        self.engine
            .output(ticket.max(0) as u64, after.max(0) as u64)
            .iter()
            .map(|l| serde_json::to_value(l).unwrap_or(Value::Null))
            .collect()
    }

    fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }
}
