//! Bounded user interactions belonging to the active chat task.
use std::{collections::HashSet, sync::Arc, time::Duration};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use specta::Type;
use tokio::{sync::Notify, time::Instant};
use tokio_util::sync::CancellationToken;

use super::{agent::AgentEvent, chat::AgentCommandPermission};

use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::ai_agent_repository::AgentJournal;

const WAIT: Duration = Duration::from_secs(60);

pub(super) async fn approve_operation(
    permission: AgentCommandPermission,
    cancellation: &CancellationToken,
    on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
    prompt: impl FnOnce() -> AppResult<QuestionSession> + Send,
) -> AppResult<bool> {
    if cancellation.is_cancelled() {
        return Err(cancelled());
    }
    if !permission.requires_confirmation(false) {
        return Ok(true);
    }
    wait_for_user(prompt()?, cancellation, on_event).await
}

pub(super) async fn wait_for_user(
    mut question: QuestionSession,
    cancellation: &CancellationToken,
    on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
) -> AppResult<bool> {
    if cancellation.is_cancelled() {
        return Err(cancelled());
    }
    // Command, MCP and device approvals share this path, even without command details.
    question.approval = true;
    let question = Arc::new(question);
    on_event(AgentEvent::QuestionPanel(Some(question.clone())))?;
    let approved = tokio::select! {
        biased;
        _ = cancellation.cancelled() => false,
        approved = question.connection_approved() => approved,
    };
    on_event(AgentEvent::QuestionPanel(None))?;
    if cancellation.is_cancelled() {
        return Err(cancelled());
    }
    Ok(approved)
}

fn cancelled() -> AppErrorDto {
    AppErrorDto::new("ai.cancelled", "Agent 操作已取消")
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct AgentQuestionOption {
    label: String,
    description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentQuestion {
    question: String,
    options: Vec<AgentQuestionOption>,
    recommended_index: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentQuestionAnswer {
    Choice(usize),
    Custom(String),
    Skip,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentQuestionBatch {
    pub(super) id: String,
    pub(super) questions: Vec<AgentQuestion>,
    answers: Vec<Option<AgentQuestionAnswer>>,
    expires_at_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    command_details: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    authorization_image: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClarificationProgress {
    expires_at_ms: i64,
    answers: Vec<Option<AgentQuestionAnswer>>,
}

pub(crate) struct QuestionSession {
    approval: bool,
    batch: Mutex<AgentQuestionBatch>,
    deadline: Option<Instant>,
    complete: Notify,
    writes: tokio::sync::Mutex<()>,
    journal: Option<(AgentJournal, String)>,
}

fn valid_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.encode_utf16().count() <= max
}

fn invalid_answer() -> AppErrorDto {
    AppErrorDto::new("ai.agent_answer_invalid", "回答或选项无效")
}

pub(crate) fn stale() -> AppErrorDto {
    AppErrorDto::new("ai.agent_question_closed", "这组问题已结束")
}

impl QuestionSession {
    pub fn new(id: String, questions: Vec<AgentQuestion>) -> AppResult<Self> {
        Self::with_timeout(id, questions, Some(WAIT))
    }

    pub(super) fn with_timeout(
        id: String,
        questions: Vec<AgentQuestion>,
        wait: Option<Duration>,
    ) -> AppResult<Self> {
        let mut titles = HashSet::new();
        if !(1..=4).contains(&questions.len())
            || !questions.iter().all(|q| {
                let mut labels = HashSet::new();
                valid_text(&q.question, 240)
                    && titles.insert(q.question.trim())
                    && (2..=3).contains(&q.options.len())
                    && q.recommended_index
                        .is_none_or(|index| index < q.options.len())
                    && q.options.iter().all(|o| {
                        valid_text(&o.label, 64)
                            && labels.insert(o.label.trim())
                            && (o.description.is_empty() || valid_text(&o.description, 160))
                    })
            })
        {
            return Err(AppErrorDto::new(
                "ai.agent_tool_arguments_invalid",
                "问题或选项无效",
            ));
        }
        Ok(Self {
            approval: false,
            batch: Mutex::new(AgentQuestionBatch {
                id,
                answers: vec![None; questions.len()],
                questions,
                command_details: None,
                authorization_image: None,
                expires_at_ms: wait.map_or(0, |wait| {
                    chrono::Utc::now().timestamp_millis() + wait.as_millis() as i64
                }),
            }),
            deadline: wait.map(|wait| Instant::now() + wait),
            complete: Notify::new(),
            writes: tokio::sync::Mutex::new(()),
            journal: None,
        })
    }

    pub(super) async fn restore_clarification(
        mut self,
        journal: &AgentJournal,
        call: &str,
    ) -> AppResult<Self> {
        let batch = self.batch.get_mut();
        if let Some(saved) = journal.clarification_progress(call).await? {
            let invalid = || AppErrorDto::new("ai.agent_checkpoint_invalid", "澄清进度无效");
            let progress: ClarificationProgress =
                serde_json::from_str(&saved).map_err(|_| invalid())?;
            if progress.answers.len() != batch.questions.len() || progress.expires_at_ms < 0 {
                return Err(invalid());
            }
            for (question, answer) in batch.questions.iter().zip(&progress.answers) {
                if let Some(answer) = answer {
                    Self::validate_answer(question, answer).map_err(|_| invalid())?;
                }
            }
            batch.answers = progress.answers;
            batch.expires_at_ms = progress.expires_at_ms;
            self.deadline = (progress.expires_at_ms != 0).then(|| {
                let remaining = progress
                    .expires_at_ms
                    .saturating_sub(chrono::Utc::now().timestamp_millis());
                Instant::now() + Duration::from_millis(remaining.max(0) as u64)
            });
            if batch.answers.iter().all(Option::is_some) {
                self.complete.notify_one();
            }
        } else {
            let initial = ClarificationProgress {
                expires_at_ms: batch.expires_at_ms,
                answers: batch.answers.clone(),
            };
            journal
                .save_clarification_progress(call, &Self::encode_progress(&initial)?)
                .await?;
        }
        self.journal = Some((journal.clone(), call.to_owned()));
        Ok(self)
    }

    fn encode_progress(progress: &ClarificationProgress) -> AppResult<String> {
        serde_json::to_string(progress)
            .map_err(|_| AppErrorDto::new("ai.agent_checkpoint_invalid", "无法编码澄清进度"))
    }

    pub(crate) fn mcp_connection(plugin: &str) -> AppResult<Self> {
        let name: String = plugin.chars().take(80).collect();
        Self::new(
            uuid::Uuid::new_v4().to_string(),
            vec![AgentQuestion {
                question: format!("允许本次任务连接并调用 MCP 服务「{name}」吗？"),
                options: vec![
                    AgentQuestionOption {
                        label: "仅本次允许".into(),
                        description: "本次任务可以调用此服务提供的工具。".into(),
                    },
                    AgentQuestionOption {
                        label: "跳过".into(),
                        description: "继续对话并保持当前 MCP 选择。".into(),
                    },
                ],
                recommended_index: Some(1),
            }],
        )
    }

    #[cfg(windows)]
    pub(crate) fn windows_command(description: String, details: String) -> AppResult<Self> {
        Self::operation(
            description,
            details,
            "以当前 Windows 用户权限执行。同一任务重复请求相同操作时沿用本次结果。",
            "跳过本次 Windows 命令。",
        )
    }

    pub(crate) fn team_recheck(details: String) -> AppResult<Self> {
        Self::operation(
            "上次已执行相同命令。允许按当前权限再次运行以验证最新结果吗？".into(),
            details,
            "仅允许本次重新执行。命令可能再次修改文件或影响外部服务。",
            "跳过本次命令，历史回执不作为新的验证结果。",
        )
    }

    pub(crate) fn ssh_command(details: String) -> AppResult<Self> {
        Self::operation(
            "允许执行这条 SSH 命令吗？".into(),
            details,
            "以所选远程账户的权限执行这条命令。",
            "跳过本次 SSH 命令。",
        )
    }

    pub(crate) fn project_git(description: &str, details: String) -> AppResult<Self> {
        Self::operation(
            format!("允许{description}吗？"),
            details,
            "仅授权此次列出的 Git 操作。",
            "跳过本次 Git 操作。",
        )
    }

    pub(crate) fn skill(description: String, details: String) -> AppResult<Self> {
        Self::operation(
            description,
            details,
            "仅授权本次列出的 Skill 操作及其共享目录影响。",
            "跳过本次 Skill 操作。",
        )
    }

    #[cfg(windows)]
    pub(crate) fn device_start(description: String, details: String) -> AppResult<Self> {
        Self::operation(
            description,
            details,
            "仅允许发起本次设备授权。",
            "不发起设备授权。",
        )
    }

    #[cfg(any(windows, test))]
    pub(crate) fn device_authorization(
        service: &str,
        png_base64: String,
        wait: Duration,
    ) -> AppResult<Self> {
        let mut session = Self::new(
            uuid::Uuid::new_v4().to_string(),
            vec![AgentQuestion {
                question: format!("使用{service}扫一扫完成登录"),
                options: vec![
                    AgentQuestionOption {
                        label: "已扫码，检查结果".into(),
                        description: "在手机确认后检查这次登录。".into(),
                    },
                    AgentQuestionOption {
                        label: "取消登录".into(),
                        description: "结束本次授权等待。".into(),
                    },
                ],
                recommended_index: Some(1),
            }],
        )?;
        session.deadline = Some(Instant::now() + wait);
        let batch = session.batch.get_mut();
        batch.expires_at_ms = chrono::Utc::now().timestamp_millis() + wait.as_millis() as i64;
        batch.authorization_image = Some(png_base64);
        Ok(session)
    }

    fn operation(
        description: String,
        details: String,
        allow: &str,
        decline: &str,
    ) -> AppResult<Self> {
        let mut session = Self::new(
            uuid::Uuid::new_v4().to_string(),
            vec![AgentQuestion {
                question: description,
                options: vec![
                    AgentQuestionOption {
                        label: "允许这项操作".into(),
                        description: allow.into(),
                    },
                    AgentQuestionOption {
                        label: "拒绝".into(),
                        description: decline.into(),
                    },
                ],
                recommended_index: Some(1),
            }],
        )?;
        session.batch.get_mut().command_details = Some(details);
        Ok(session)
    }

    async fn wait_for_answers(&self) {
        if let Some(deadline) = self.deadline {
            let _ = tokio::time::timeout_at(deadline, self.complete.notified()).await;
        } else {
            self.complete.notified().await;
        }
    }

    pub(crate) async fn connection_approved(&self) -> bool {
        self.wait_for_answers().await;
        matches!(
            self.batch.lock().answers.as_slice(),
            [Some(AgentQuestionAnswer::Choice(0))]
        )
    }

    // The tray needs only the kind of pending input, never the prompt or authorization image.
    pub(super) fn pending_approval(&self) -> Option<bool> {
        let batch = self.batch.lock();
        self.awaiting_answer(&batch).then_some(self.approval)
    }

    pub fn snapshot(&self) -> Option<AgentQuestionBatch> {
        let batch = self.batch.lock();
        self.awaiting_answer(&batch).then(|| batch.clone())
    }

    fn awaiting_answer(&self, batch: &AgentQuestionBatch) -> bool {
        self.deadline
            .is_none_or(|deadline| Instant::now() < deadline)
            && batch.answers.iter().any(Option::is_none)
    }

    fn validate_answer(question: &AgentQuestion, answer: &AgentQuestionAnswer) -> AppResult<()> {
        match answer {
            AgentQuestionAnswer::Choice(i) if *i >= question.options.len() => Err(invalid_answer()),
            AgentQuestionAnswer::Custom(text) if !valid_text(text, 1000) => Err(invalid_answer()),
            _ => Ok(()),
        }
    }

    fn apply_answer(
        &self,
        batch: &AgentQuestionBatch,
        id: &str,
        entry: Option<(usize, AgentQuestionAnswer)>,
    ) -> AppResult<ClarificationProgress> {
        if batch.id != id
            || self
                .deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
            || batch.answers.iter().all(Option::is_some)
        {
            return Err(stale());
        }
        let mut answers = batch.answers.clone();
        if let Some((index, answer)) = entry {
            let question = batch.questions.get(index).ok_or_else(invalid_answer)?;
            Self::validate_answer(question, &answer)?;
            answers[index] = Some(answer);
        } else {
            for answer in &mut answers {
                answer.get_or_insert(AgentQuestionAnswer::Skip);
            }
        }
        Ok(ClarificationProgress {
            expires_at_ms: batch.expires_at_ms,
            answers,
        })
    }

    fn publish_answer(&self, batch: &mut AgentQuestionBatch, progress: ClarificationProgress) {
        batch.answers = progress.answers;
        if batch.answers.iter().all(Option::is_some) {
            self.complete.notify_one();
        }
    }

    pub fn answer(&self, id: &str, entry: Option<(usize, AgentQuestionAnswer)>) -> AppResult<()> {
        let mut batch = self.batch.lock();
        let progress = self.apply_answer(&batch, id, entry)?;
        self.publish_answer(&mut batch, progress);
        Ok(())
    }

    pub(crate) async fn respond(
        &self,
        id: &str,
        entry: Option<(usize, AgentQuestionAnswer)>,
    ) -> AppResult<()> {
        let Some((journal, call)) = &self.journal else {
            return self.answer(id, entry);
        };
        let _write = self.writes.lock().await;
        let progress = self.apply_answer(&self.batch.lock(), id, entry)?;
        journal
            .save_clarification_progress(call, &Self::encode_progress(&progress)?)
            .await?;
        self.publish_answer(&mut self.batch.lock(), progress);
        Ok(())
    }

    pub async fn result(&self) -> Value {
        self.wait_for_answers().await;
        let _write = self.writes.lock().await;
        let batch = self.batch.lock();
        let answers = batch
            .questions
            .iter()
            .zip(&batch.answers)
            .map(|(q, answer)| {
                let (source, value) = match answer {
                    Some(AgentQuestionAnswer::Choice(i)) => {
                        ("choice", Some(q.options[*i].label.as_str()))
                    }
                    Some(AgentQuestionAnswer::Custom(text)) => ("custom", Some(text.trim())),
                    Some(AgentQuestionAnswer::Skip) => ("skipped", None),
                    None => match q.recommended_index {
                        Some(index) => (
                            "timeout_recommendation",
                            Some(q.options[index].label.as_str()),
                        ),
                        None => ("timeout", None),
                    },
                };
                json!({"question": q.question, "source": source, "answer": value})
            })
            .collect::<Vec<_>>();
        json!({"answers": answers})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tray_distinguishes_approvals_from_questions() {
        let mut input = batch();
        assert_eq!(input.pending_approval(), Some(false));
        input.deadline = Some(Instant::now());
        assert_eq!(input.pending_approval(), None);

        for question in [
            QuestionSession::operation("操作".into(), "详情".into(), "同意", "拒绝").unwrap(),
            QuestionSession::mcp_connection("fixture").unwrap(),
            QuestionSession::device_authorization("设备", "image".into(), WAIT).unwrap(),
        ] {
            let approved = wait_for_user(question, &CancellationToken::new(), &mut |event| {
                if let AgentEvent::QuestionPanel(Some(prompt)) = event {
                    assert_eq!(prompt.pending_approval(), Some(true));
                    let id = prompt.snapshot().unwrap().id;
                    prompt.answer(&id, Some((0, AgentQuestionAnswer::Choice(1))))?;
                    assert_eq!(prompt.pending_approval(), None);
                }
                Ok(())
            })
            .await
            .unwrap();
            assert!(!approved);
        }
    }

    #[tokio::test]
    async fn operation_approval_respects_task_permission() {
        let token = CancellationToken::new();
        let mut unexpected_event = |_| panic!("full access opened a manual approval panel");
        assert!(
            approve_operation(
                AgentCommandPermission::FullAccess,
                &token,
                &mut unexpected_event,
                || panic!("full access constructed a manual approval prompt"),
            )
            .await
            .unwrap()
        );

        for index in [0, 1] {
            let mut visibility = Vec::new();
            let approved = approve_operation(
                AgentCommandPermission::AskApproval,
                &token,
                &mut |event| {
                    match event {
                        AgentEvent::QuestionPanel(Some(prompt)) => {
                            visibility.push(true);
                            let batch = prompt.snapshot().unwrap();
                            prompt
                                .answer(&batch.id, Some((0, AgentQuestionAnswer::Choice(index))))?;
                        }
                        AgentEvent::QuestionPanel(None) => visibility.push(false),
                        _ => panic!("unexpected event in operation approval"),
                    }
                    Ok(())
                },
                || QuestionSession::skill("允许截取网页画面吗？".into(), "仅用于本次测试。".into()),
            )
            .await
            .unwrap();
            assert_eq!(approved, index == 0);
            assert_eq!(visibility, [true, false]);
        }

        token.cancel();
        let error = approve_operation(
            AgentCommandPermission::FullAccess,
            &token,
            &mut unexpected_event,
            || panic!("cancelled task constructed a manual approval prompt"),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, "ai.cancelled");
    }

    #[tokio::test]
    async fn mcp_connection_requires_an_actual_affirmative_choice() {
        for (answer, allowed) in [
            (AgentQuestionAnswer::Choice(0), true),
            (AgentQuestionAnswer::Choice(1), false),
            (AgentQuestionAnswer::Custom("仅本次允许".into()), false),
            (AgentQuestionAnswer::Skip, false),
        ] {
            let question = QuestionSession::mcp_connection("fixture").unwrap();
            let id = question.snapshot().unwrap().id;
            question.answer(&id, Some((0, answer))).unwrap();
            assert_eq!(question.connection_approved().await, allowed);
        }
        let mut expired = QuestionSession::mcp_connection("fixture").unwrap();
        expired.deadline = Some(Instant::now());
        assert!(!expired.connection_approved().await);
    }

    fn sample() -> Value {
        json!({"question":"哪种目标？","options":[{"label":"甲","description":"第一种"},{"label":"乙","description":"第二种"}],"recommendedIndex":1})
    }

    fn batch() -> QuestionSession {
        let mut second = sample();
        second["question"] = json!("哪种范围？");
        QuestionSession::new(
            "batch".into(),
            serde_json::from_value(json!([sample(), second])).unwrap(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn timeout_retains_confirmed_answer_and_recommends_only_for_missing_answers() {
        let mut session = batch();
        assert_eq!(WAIT, Duration::from_secs(60));
        session
            .answer(
                "batch",
                Some((0, AgentQuestionAnswer::Custom(" 指定 ".into()))),
            )
            .unwrap();
        session.deadline = Some(Instant::now());
        assert!(
            session
                .answer("batch", Some((1, AgentQuestionAnswer::Skip)))
                .is_err()
        );
        let result = session.result().await;
        assert_eq!(result["answers"][0]["answer"], "指定");
        assert_eq!(result["answers"][1]["source"], "timeout_recommendation");
        assert_eq!(result["answers"][1]["answer"], "乙");
        assert!(session.snapshot().is_none());
    }

    #[tokio::test]
    async fn timeout_without_a_recommendation_leaves_the_answer_empty() {
        let questions = serde_json::from_value(json!([{
            "question": "选哪项？",
            "options": [{"label": "甲", "description": ""}, {"label": "乙", "description": ""}]
        }]))
        .unwrap();
        let mut session = QuestionSession::new("batch".into(), questions).unwrap();
        session.deadline = Some(Instant::now());
        let result = session.result().await;
        assert_eq!(result["answers"][0]["source"], "timeout");
        assert!(result["answers"][0]["answer"].is_null());
    }

    #[tokio::test]
    async fn close_preserves_confirmed_choices_and_skips_remaining_without_consent() {
        let session = batch();
        assert!(session.answer("stale", None).is_err());
        assert!(
            session
                .answer("batch", Some((3, AgentQuestionAnswer::Skip)))
                .is_err()
        );
        assert!(
            session
                .answer("batch", Some((0, AgentQuestionAnswer::Choice(2))))
                .is_err()
        );
        assert!(
            session
                .answer("batch", Some((0, AgentQuestionAnswer::Custom("  ".into()))))
                .is_err()
        );
        session
            .answer("batch", Some((0, AgentQuestionAnswer::Choice(0))))
            .unwrap();
        assert!(session.snapshot().unwrap().answers[0].is_some());
        session.answer("batch", None).unwrap();
        let result = session.result().await;
        assert_eq!(result["answers"][0]["answer"], "甲");
        assert_eq!(result["answers"][1]["source"], "skipped");
        assert!(session.answer("batch", None).is_err());
    }

    #[test]
    fn rejects_invalid_batch_before_display() {
        for questions in [json!([]), json!([sample(), sample()]), {
            let mut q = sample();
            q["recommendedIndex"] = json!(2);
            json!([q])
        }] {
            assert!(
                QuestionSession::new("batch".into(), serde_json::from_value(questions).unwrap())
                    .is_err()
            );
        }
    }
}
