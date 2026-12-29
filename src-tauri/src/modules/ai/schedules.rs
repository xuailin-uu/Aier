//! Local wall-clock schedules. Persist the claim before launching any model work.
use super::*;
use crate::infrastructure::{ai_schedule_file::ScheduleFile, protection::DataProtector};
use crate::modules::ai::domain::{GenerationDefaults, validate_generation};
use chrono::{Datelike, Local, NaiveDate, NaiveTime, TimeZone, Timelike};

const LIMIT: usize = 64;
fn invalid(message: &str) -> AppErrorDto {
    AppErrorDto::new("ai.schedule_invalid", message)
}

#[derive(Clone, Debug, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum AiScheduleRule {
    Once { date: String, time: String },
    Hourly { minute: u8 },
    Daily { time: String },
    Workdays { time: String },
    Weekly { weekdays: Vec<u8>, time: String },
    Monthly { day: u8, time: String },
    Yearly { month: u8, day: u8, time: String },
}

impl AiScheduleRule {
    fn next(&self, after: DateTime<Local>) -> AppResult<Option<DateTime<Local>>> {
        let clock = |text: &str| {
            NaiveTime::parse_from_str(text, "%H:%M")
                .ok()
                .filter(|_| text.len() == 5)
                .ok_or_else(|| invalid("时间应为 HH:mm"))
        };
        let local =
            |date: NaiveDate, time| Local.from_local_datetime(&date.and_time(time)).earliest();
        let mut date = after.date_naive();
        let time = match self {
            Self::Once { date, time } => {
                let d =
                    NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|_| invalid("日期无效"))?;
                return local(d, clock(time)?)
                    .map(|at| (at > after).then_some(at))
                    .ok_or_else(|| invalid("该本地时间不存在"));
            }
            Self::Hourly { minute } => {
                if *minute > 59 {
                    return Err(invalid("分钟必须在 0 至 59 之间"));
                }
                for offset in 0..=48 {
                    let hour = after.hour() + offset;
                    let d = date
                        .checked_add_days(chrono::Days::new((hour / 24).into()))
                        .ok_or_else(|| invalid("日期越界"))?;
                    if let Some(t) = NaiveTime::from_hms_opt(hour % 24, (*minute).into(), 0)
                        && let Some(at) = local(d, t)
                        && at > after
                    {
                        return Ok(Some(at));
                    }
                }
                return Err(invalid("无法计算下一小时"));
            }
            Self::Weekly { weekdays, .. }
                if weekdays.is_empty()
                    || weekdays.len() > 7
                    || weekdays.iter().any(|d| !(1..=7).contains(d))
                    || weekdays.iter().collect::<HashSet<_>>().len() != weekdays.len() =>
            {
                return Err(invalid("请选择不重复的周一到周日"));
            }
            Self::Monthly { day, .. } if !(1..=31).contains(day) => {
                return Err(invalid("日期必须在 1 至 31 之间"));
            }
            Self::Yearly { month, day, .. }
                if NaiveDate::from_ymd_opt(2000, (*month).into(), (*day).into()).is_none() =>
            {
                return Err(invalid("月份和日期不匹配"));
            }
            Self::Daily { time }
            | Self::Workdays { time }
            | Self::Weekly { time, .. }
            | Self::Monthly { time, .. }
            | Self::Yearly { time, .. } => clock(time)?,
        };
        // Leap days can be eight years apart across a non-leap century.
        for _ in 0..=366 * 8 {
            let weekday = date.weekday().number_from_monday() as u8;
            let matches = match self {
                Self::Daily { .. } => true,
                Self::Workdays { .. } => weekday <= 5,
                Self::Weekly { weekdays, .. } => weekdays.contains(&weekday),
                Self::Monthly { day, .. } => date.day() == u32::from(*day),
                Self::Yearly { month, day, .. } => {
                    date.month() == u32::from(*month) && date.day() == u32::from(*day)
                }
                _ => false,
            };
            if matches
                && let Some(at) = local(date, time)
                && at > after
            {
                return Ok(Some(at));
            }
            date = date.succ_opt().ok_or_else(|| invalid("日期越界"))?;
        }
        Err(invalid("无法计算下次运行时间"))
    }
}

#[derive(Clone, Serialize, Deserialize, Type, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiScheduleInput {
    pub prompt: String,
    pub rule: AiScheduleRule,
    pub model_config_id: String,
    pub selections: Vec<ExtraBodySelection>,
    pub generation: GenerationDefaults,
    pub web_search: bool,
}
#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiScheduledTask {
    pub id: String,
    pub input: AiScheduleInput,
    pub next_run: Option<String>,
    pub running: bool,
    pub paused: bool,
    pub conversation_id: Option<String>,
    pub last_result: Option<String>,
    pub task_id: Option<String>,
    pub origin: Option<String>,
}
#[derive(Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiSchedules {
    pub background: bool,
    pub tasks: Vec<AiScheduledTask>,
}
#[derive(Deserialize, Type)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum AiScheduleChange {
    Save {
        id: Option<String>,
        input: AiScheduleInput,
    },
    Pause {
        id: String,
        paused: bool,
    },
    Remove {
        id: String,
    },
    Background {
        enabled: bool,
    },
}
impl AiScheduleInput {
    fn validate(&self) -> AppResult<()> {
        if self.prompt.trim().is_empty()
            || self.prompt.chars().count() > 4000
            || self.prompt.contains('\0')
            || self.model_config_id.is_empty()
            || self.model_config_id.len() > 256
            || serde_json::to_vec(&self.selections).map_or(true, |v| v.len() > 16384)
        {
            return Err(invalid("请检查任务描述、模型及参数，描述限 4000 字"));
        }
        Ok(())
    }
    async fn check_model(&self, ai: &AiService) -> AppResult<()> {
        self.validate()?;
        let model = ai.resolve_chat_model(Some(&self.model_config_id)).await?;
        validate_generation(&self.generation, model.config.context_window)?;
        render_extra_body_with_selections(
            &model.config,
            &SemanticAiOptions::default(),
            &self.selections,
        )?;
        Ok(())
    }
    fn next(&self, now: DateTime<Local>) -> AppResult<String> {
        self.rule
            .next(now)?
            .map(|at| at.to_rfc3339())
            .ok_or_else(|| invalid("请选择未来的执行时间"))
    }
}
impl AiSchedules {
    fn item(&mut self, id: &str) -> AppResult<&mut AiScheduledTask> {
        self.tasks
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| invalid("定时任务已不存在"))
    }
    fn change(
        &mut self,
        op: AiScheduleChange,
        origin: Option<String>,
        now: DateTime<Local>,
    ) -> AppResult<()> {
        match op {
            AiScheduleChange::Background { enabled } => self.background = enabled,
            AiScheduleChange::Save { id, mut input } => {
                input.prompt = input.prompt.trim().into();
                input.validate()?;
                if origin.is_some()
                    && self
                        .tasks
                        .iter()
                        .any(|t| t.origin == origin || (t.input == input && t.next_run.is_some()))
                {
                    return Ok(());
                }
                let next_run = Some(input.next(now)?);
                if let Some(id) = id {
                    let task = self.item(&id)?;
                    if task.running {
                        return Err(invalid("请等本次执行结束后再编辑"));
                    }
                    task.input = input;
                    // Editing an intentionally paused schedule must not resume it.
                    task.next_run = if task.paused { None } else { next_run };
                } else {
                    if self.tasks.len() >= LIMIT {
                        return Err(invalid("最多保存 64 个定时任务"));
                    }
                    self.tasks.push(AiScheduledTask {
                        id: uuid::Uuid::new_v4().to_string(),
                        input,
                        next_run,
                        running: false,
                        paused: false,
                        conversation_id: None,
                        last_result: None,
                        task_id: None,
                        origin,
                    });
                }
            }
            AiScheduleChange::Pause { id, paused } => {
                let t = self.item(&id)?;
                t.next_run = if paused {
                    None
                } else {
                    Some(t.input.next(now)?)
                };
                t.paused = paused;
            }
            AiScheduleChange::Remove { id } => {
                if self.item(&id)?.running {
                    return Err(invalid("请先停止执行中的任务"));
                }
                self.tasks.retain(|t| t.id != id);
            }
        }
        Ok(())
    }
    fn due(&self, now: DateTime<Local>) -> Option<String> {
        if self.tasks.iter().filter(|t| t.running).count() >= 2 {
            return None;
        }
        self.tasks
            .iter()
            .filter(|t| !t.paused && !t.running)
            .filter_map(|t| {
                Some((
                    DateTime::parse_from_rfc3339(t.next_run.as_deref()?).ok()?,
                    &t.id,
                ))
            })
            .filter(|(at, _)| *at <= now)
            .min()
            .map(|(_, id)| id.clone())
    }
    fn claim(&mut self, now: DateTime<Local>) -> AppResult<Option<AiScheduledTask>> {
        let Some(id) = self.due(now) else {
            return Ok(None);
        };
        let t = self.item(&id)?;
        t.next_run = t.input.rule.next(now)?.map(|at| at.to_rfc3339());
        t.running = true;
        t.last_result = None;
        t.task_id = None;
        Ok(Some(t.clone()))
    }
}

type Store = (ScheduleFile, AiSchedules);
pub(super) struct Scheduler {
    root: PathBuf,
    protector: Arc<dyn DataProtector>,
    store: tokio::sync::OnceCell<Arc<Mutex<Store>>>,
    hidden: Arc<std::sync::atomic::AtomicBool>,
    wake: Notify,
    stop: CancellationToken,
    worker: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    changed: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>>,
}
impl Scheduler {
    pub(super) fn new(root: &Path, protector: Arc<dyn DataProtector>) -> Self {
        Self {
            root: root.into(),
            protector,
            store: Default::default(),
            hidden: Default::default(),
            wake: Default::default(),
            stop: Default::default(),
            worker: Default::default(),
            changed: Default::default(),
        }
    }
    pub(super) fn shutdown(&self) {
        self.stop.cancel()
    }
    pub(super) async fn join(&self) {
        let handle = self.worker.lock().take();
        if let Some(handle) = handle {
            let _ = handle.await;
        }
    }
    pub(super) fn wake(&self) {
        self.wake.notify_one()
    }
}
impl AiChatService {
    async fn schedule_store(&self) -> AppResult<Arc<Mutex<Store>>> {
        let scheduler = &self.inner.scheduler;
        scheduler
            .store
            .get_or_try_init(|| async {
                let root = scheduler.root.clone();
                let protector = scheduler.protector.clone();
                projects::blocking(self.inner.blocking_slots.clone(), move || {
                    let file = ScheduleFile::open(&root, protector)?;
                    let data: AiSchedules = file.load()?;
                    if data.tasks.len() > LIMIT {
                        return Err(invalid("定时任务数据越界"));
                    }
                    for t in &data.tasks {
                        t.input.validate()?;
                        t.input.rule.next(Local::now())?;
                        if t.next_run
                            .as_ref()
                            .is_some_and(|s| DateTime::parse_from_rfc3339(s).is_err())
                        {
                            return Err(invalid("下次运行时间损坏"));
                        }
                    }
                    Ok(Arc::new(Mutex::new((file, data))))
                })
                .await
            })
            .await
            .cloned()
    }
    pub async fn schedules(&self) -> AppResult<AiSchedules> {
        let store = self.schedule_store().await?;
        projects::blocking(self.inner.blocking_slots.clone(), move || {
            Ok(store.lock().1.clone())
        })
        .await
    }
    async fn update_schedule<T: Send + 'static>(
        &self,
        edit: impl FnOnce(&mut AiSchedules) -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let store = self.schedule_store().await?;
        let result = projects::blocking(self.inner.blocking_slots.clone(), move || {
            let mut guard = store.lock();
            let mut next = guard.1.clone();
            let result = edit(&mut next)?;
            guard.0.save(&next)?;
            guard.1 = next;
            Ok(result)
        })
        .await?;
        let scheduler = &self.inner.scheduler;
        if let Some(emit) = scheduler.changed.get() {
            emit()
        }
        scheduler.wake();
        Ok(result)
    }
    pub async fn change_schedule(
        &self,
        ai: &AiService,
        change: AiScheduleChange,
    ) -> AppResult<AiSchedules> {
        if let AiScheduleChange::Save { input, .. } = &change {
            input.check_model(ai).await?
        }
        self.update_schedule(move |data| {
            data.change(change, None, Local::now())?;
            Ok(data.clone())
        })
        .await
    }
}

impl AiChatService {
    pub fn set_window_hidden(&self, hidden: bool) {
        let scheduler = &self.inner.scheduler;
        scheduler
            .hidden
            .store(hidden, std::sync::atomic::Ordering::Release);
        scheduler.wake();
    }

    pub fn start_scheduler(
        &self,
        ai: Arc<AiService>,
        search: Arc<WebSearchService>,
        emit: impl Fn() + Send + Sync + 'static,
    ) {
        let scheduler = &self.inner.scheduler;
        let mut worker = scheduler.worker.lock();
        if worker.is_some() || scheduler.stop.is_cancelled() {
            return;
        }
        let _ = scheduler.changed.set(Box::new(emit));
        let chat = self.clone();
        let reg = self
            .inner
            .tasks
            .register_background_service("ai-schedules", "schedule-worker");
        self.inner.tasks.set_state(&reg.id, TaskState::Running);
        *worker = Some(tauri::async_runtime::spawn(async move {
            let s = &chat.inner.scheduler;
            while !s.stop.is_cancelled() && !reg.cancellation.is_cancelled() {
                let delay = match chat.schedule_tick(&ai, &search).await {
                    Ok(delay) => delay,
                    Err(error) => {
                        tracing::warn!(code=%error.code,"schedule dispatcher deferred");
                        Duration::from_secs(30)
                    }
                };
                tokio::select! {
                    _=s.stop.cancelled()=>break,
                    _=reg.cancellation.cancelled()=>break,
                    _=s.wake.notified()=>{},
                    _=tokio::time::sleep(delay)=>{},
                }
            }
            chat.inner.tasks.remove(&reg.id);
        }));
    }

    async fn schedule_tick(
        &self,
        ai: &Arc<AiService>,
        search: &Arc<WebSearchService>,
    ) -> AppResult<Duration> {
        let snapshot = self.schedules().await?;
        if snapshot
            .tasks
            .iter()
            .all(|t| !t.running && t.next_run.is_none())
        {
            // There is no clock deadline. Edits notify the worker even when no timer is due.
            return Ok(Duration::from_secs(24 * 60 * 60));
        }
        for t in snapshot.tasks.iter().filter(|t| t.running) {
            if t.conversation_id.as_ref().is_some_and(|id| {
                self.inner.active.lock().get(id).is_some_and(|a| {
                    a.scheduled.is_some()
                        && t.task_id.as_ref().is_none_or(|key| key == &a.task.task_id)
                })
            }) {
                continue;
            }
            let result = match t
                .task_id
                .as_ref()
                .and_then(|id| self.inner.finished.lock().get(id).map(|task| task.status))
            {
                Some(AiChatTaskStatus::Completed) => "已完成",
                Some(AiChatTaskStatus::Cancelled) => "已取消",
                Some(_) => "执行失败，请查看会话",
                None => "上次运行中断，请查看会话",
            };
            self.finish_schedule(t.id.clone(), result.to_owned())
                .await?;
        }
        let hidden = self.inner.scheduler.hidden.clone();
        if !snapshot.background && hidden.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(Duration::from_secs(30));
        }
        let now = Local::now();
        if snapshot.due(now).is_some()
            && let Some(task) = self
                .update_schedule(move |s| {
                    if !s.background && hidden.load(std::sync::atomic::Ordering::Acquire) {
                        return Ok(None);
                    }
                    s.claim(Local::now())
                })
                .await?
        {
            let id = task.id.clone();
            match self.launch_scheduled(ai, search, &task).await {
                Ok(run) => {
                    self.update_schedule(move |data| {
                        let t = data.item(&id)?;
                        t.task_id = Some(run.task_id);
                        t.conversation_id = Some(run.conversation_id);
                        Ok(())
                    })
                    .await?
                }
                Err(e) => self.finish_schedule(id, e.message).await?,
            }
        }
        // Bound the delay after a clock jump or system sleep. Completion and edits wake us immediately.
        Ok(snapshot
            .tasks
            .iter()
            .filter(|t| !t.running && !t.paused)
            .filter_map(|t| {
                let at = DateTime::parse_from_rfc3339(t.next_run.as_deref()?).ok()?;
                at.signed_duration_since(now).to_std().ok()
            })
            .min()
            .unwrap_or(Duration::from_secs(30))
            .clamp(Duration::from_millis(100), Duration::from_secs(30)))
    }
    async fn finish_schedule(&self, id: String, result: String) -> AppResult<()> {
        self.update_schedule(move |data| {
            let task = data.item(&id)?;
            task.running = false;
            task.last_result = Some(result);
            Ok(())
        })
        .await
    }
    async fn launch_scheduled(
        &self,
        ai: &Arc<AiService>,
        search: &Arc<WebSearchService>,
        task: &AiScheduledTask,
    ) -> AppResult<AiChatTask> {
        task.input.check_model(ai).await?;
        let prior = if let Some(id) = &task.conversation_id {
            match self.conversation(id).await {
                Ok(c) => Some(c),
                Err(e) if e.code == "ai.chat_not_found" => None,
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        let input = &task.input;
        let conversation_id = match prior {
            Some(c) => c.id,
            None => {
                let label: String = input
                    .prompt
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(32)
                    .collect();
                let c = self
                    .create_conversation(CreateAiChatConversationRequest {
                        agent_mode: true,
                        title: Some(format!("定时 · {label}")),
                        group_id: None,
                        model_config_id: Some(input.model_config_id.clone()),
                    })
                    .await?;
                let id = task.id.clone();
                let key = c.id.clone();
                self.update_schedule(move |data| {
                    data.item(&id)?.conversation_id = Some(key);
                    Ok(())
                })
                .await?;
                c.id
            }
        };
        let request = StartAiChatGenerationRequest {
            knowledge: None,
            conversation_id,
            model_config_id: Some(input.model_config_id.clone()),
            content: input.prompt.clone(),
            attachment_ids: vec![],
            regenerate_assistant_message_id: None,
            web_search_enabled: input.web_search,
            web_search_options: None,
            generation_kind: AiChatGenerationKind::Chat,
            context_compression: false,
            extra_body_selections: input.selections.clone(),
            mcp_plugin_ids: vec![],
            command_permission: AgentCommandPermission::AskApproval,
            image_generation_options: None,
        };
        self.start_generation_with_routing(
            ai.clone(),
            Some(search.clone()),
            request,
            GenerationRoute::Scheduled(input.generation.clone()),
        )
        .await
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ToolInput {
    prompt: String,
    rule: AiScheduleRule,
    model: Option<String>,
    selections: Option<Vec<ExtraBodySelection>>,
    #[serde(default)]
    generation: GenerationDefaults,
    #[serde(default)]
    web_search: bool,
}

impl AiChatService {
    pub(in crate::modules::ai) async fn schedule_tool(
        &self,
        ai: &AiService,
        active: &ActiveChatTask,
        call_id: &str,
        args: serde_json::Value,
    ) -> AppResult<serde_json::Value> {
        if self.is_team_host() || active.scheduled.is_some() || active.cancellation.is_cancelled() || call_id.len() > 256 {
            return Err(invalid("本次执行不能创建定时任务"));
        }
        let tool: ToolInput =
            serde_json::from_value(args).map_err(|_| invalid("请检查任务描述及重复规则"))?;
        let current = active
            .task
            .model_config_id
            .as_deref()
            .ok_or_else(|| invalid("当前模型不可用"))?;
        let model_config_id = if let Some(name) = tool.model.filter(|s| !s.is_empty()) {
            let candidates: Vec<_> = ai
                .list_models()
                .await?
                .into_iter()
                .filter(|m| {
                    m.purpose == crate::modules::ai::domain::AiModelPurpose::Chat
                        && (m.id == name || m.model_id == name || m.display_name == name)
                })
                .collect();
            if candidates.len() != 1 {
                return Err(invalid("找不到唯一匹配的对话模型，请确认模型名称"));
            }
            candidates[0].id.clone()
        } else {
            current.to_string()
        };
        let selections = tool.selections.unwrap_or_else(|| {
            if current == model_config_id {
                active.extra_body_selections.as_ref().clone()
            } else {
                Vec::new()
            }
        });
        let input = AiScheduleInput {
            prompt: tool.prompt.trim().to_owned(),
            generation: tool.generation,
            rule: tool.rule,
            model_config_id,
            selections,
            web_search: tool.web_search,
        };
        input.check_model(ai).await?;
        let origin = format!("{}:{call_id}", active.task.task_id);
        let cancellation = active.cancellation.clone();
        self.update_schedule(move |data| {
            if cancellation.is_cancelled() {
                return Err(chat_cancelled_error());
            }
            let save = AiScheduleChange::Save {
                id: None,
                input: input.clone(),
            };
            data.change(save, Some(origin.clone()), Local::now())?;
            let task = data
                .tasks
                .iter()
                .find(|task| {
                    task.origin.as_ref() == Some(&origin)
                        || (task.input == input && task.next_run.is_some())
                })
                .ok_or_else(|| invalid("无法确认任务"))?;
            Ok(serde_json::json!({
                "id": task.id, "nextRun": task.next_run, "rule": task.input.rule,
                "modelConfigId": task.input.model_config_id, "background": data.background,
                "paused": task.paused,
            }))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AiScheduleRule::*;
    fn at(s: &str) -> DateTime<Local> {
        Local
            .from_local_datetime(
                &chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap(),
            )
            .earliest()
            .unwrap()
    }
    #[test]
    fn schedule_calendar_boundaries() {
        let start = at("2026-01-30 09:00");
        for (rule, expected) in [
            (Hourly { minute: 0 }, "2026-01-30 10:00"),
            (
                Daily {
                    time: "09:00".into(),
                },
                "2026-01-31 09:00",
            ),
            (
                Workdays {
                    time: "08:45".into(),
                },
                "2026-02-02 08:45",
            ),
            (
                Weekly {
                    weekdays: vec![7, 3],
                    time: "12:15".into(),
                },
                "2026-02-01 12:15",
            ),
            (
                Monthly {
                    day: 31,
                    time: "08:00".into(),
                },
                "2026-01-31 08:00",
            ),
            (
                Yearly {
                    month: 2,
                    day: 29,
                    time: "08:00".into(),
                },
                "2028-02-29 08:00",
            ),
        ] {
            assert_eq!(rule.next(start).unwrap(), Some(at(expected)))
        }
        assert_eq!(
            Monthly {
                day: 31,
                time: "09:00".into()
            }
            .next(at("2026-01-31 09:00"))
            .unwrap(),
            Some(at("2026-03-31 09:00"))
        );
        let once = Once {
            date: "2026-01-30".into(),
            time: "09:01".into(),
        };
        assert!(once.next(start).unwrap().is_some());
        assert!(once.next(at("2026-01-30 09:01")).unwrap().is_none());
    }
    #[test]
    fn schedule_rejects_invalid_calendar() {
        for rule in [
            Hourly { minute: 60 },
            Weekly {
                weekdays: vec![],
                time: "12:15".into(),
            },
            Weekly {
                weekdays: vec![1, 1],
                time: "09:00".into(),
            },
            Yearly {
                month: 4,
                day: 31,
                time: "10:00".into(),
            },
            Daily {
                time: "25:00".into(),
            },
            Monthly {
                day: 0,
                time: "08:00".into(),
            },
        ] {
            assert!(rule.next(Local::now()).is_err())
        }
    }
    #[test]
    fn schedule_replay_downtime_pause_and_storage() {
        let dir = tempfile::tempdir().unwrap();
        let protector = Arc::new(crate::infrastructure::protection::TestDataProtector);
        let file = ScheduleFile::open(dir.path(), protector.clone()).unwrap();
        assert!(ScheduleFile::open(dir.path(), protector.clone()).is_err());
        let mut s: AiSchedules = file.load().unwrap();
        let create = || AiScheduleChange::Save {
            id: None,
            input: AiScheduleInput {
                rule: Hourly { minute: 10 },
                model_config_id: "test".into(),
                generation: Default::default(),
                web_search: false,
                prompt: "测试任务".into(),
                selections: vec![],
            },
        };
        for _ in 0..2 {
            s.change(create(), Some("call".into()), at("2026-01-01 09:00"))
                .unwrap()
        }
        assert_eq!(s.tasks.len(), 1);
        let later = at("2026-01-02 18:50");
        let task = s.claim(later).unwrap().unwrap();
        assert_eq!(task.next_run, Some(at("2026-01-02 19:10").to_rfc3339()));
        assert!(s.claim(later).unwrap().is_none());
        assert!(
            s.change(
                AiScheduleChange::Remove {
                    id: task.id.clone()
                },
                None,
                later
            )
            .is_err()
        );
        s.change(
            AiScheduleChange::Pause {
                id: task.id,
                paused: true,
            },
            None,
            later,
        )
        .unwrap();
        file.save(&s).unwrap();
        drop(file);
        let file = ScheduleFile::open(dir.path(), protector).unwrap();
        let s: AiSchedules = file.load().unwrap();
        assert!(s.tasks[0].paused && s.tasks[0].next_run.is_none());
        std::fs::write(dir.path().join("ai-schedules.json"), "{}").unwrap();
        assert!(file.load::<AiSchedules>().is_err());
    }
    #[test]
    fn schedule_once_is_consumed_and_two_runs_fill_the_worker_budget() {
        let mut s = AiSchedules::default();
        let start = at("2027-01-01 08:00");
        let due = at("2027-01-01 08:01");
        for i in 0..3 {
            let input = AiScheduleInput {
                prompt: format!("一次性任务 {i}"),
                model_config_id: "mock".into(),
                selections: vec![],
                generation: Default::default(),
                web_search: false,
                rule: Once {
                    date: "2027-01-01".into(),
                    time: "08:01".into(),
                },
            };
            s.change(AiScheduleChange::Save { id: None, input }, None, start)
                .unwrap();
        }
        assert!(s.claim(start).unwrap().is_none());
        let first = s.claim(due).unwrap().unwrap();
        assert!(first.next_run.is_none());
        assert!(s.claim(due).unwrap().is_some());
        assert!(s.claim(due).unwrap().is_none());
        s.item(&first.id).unwrap().running = false;
        assert_ne!(s.claim(due).unwrap().unwrap().id, first.id);
        assert!(s.tasks.iter().all(|t| t.next_run.is_none()));
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires bundled Agent runtime; local mock provider only"]
    async fn schedule_chat_tool_and_background_run() {
        use super::super::agent_tests::{
            conversation, fixture, mock_provider, request, terminal_message,
        };
        use crate::infrastructure::{
            protection::TestDataProtector, web_search_repository::WebSearchRepository,
        };
        let (base, requests, server) = mock_provider().await;
        let (dir, chat, ai, first, second) = fixture(&base).await;
        let session = conversation(&chat, false, &first.id).await;
        let run = chat
            .start_desktop_generation(
                ai.clone(),
                None,
                request(&session.id, "每天早上9点定时查询日期"),
                Channel::new(|_| Ok(())),
            )
            .await
            .unwrap();
        let msg = terminal_message(&chat, &run).await;
        assert_eq!(
            msg.status,
            AiChatMessageStatus::Completed,
            "{:?}",
            msg.agent_failure_code
        );
        assert_eq!(msg.tool_calls[0].name, "create_scheduled_task");
        assert_eq!(
            msg.tool_calls[0].status,
            crate::modules::ai::agent::AgentToolStatus::Completed,
            "{:?}",
            msg.tool_calls[0].output
        );
        let mut data = chat.schedules().await.unwrap();
        let task = data.tasks.pop().unwrap();
        assert_eq!(task.input.model_config_id, first.id);
        let mut input = task.input;
        input.model_config_id = second.id.clone();
        input.generation.temperature = Some(0.65);
        chat.change_schedule(
            &ai,
            AiScheduleChange::Save {
                id: Some(task.id),
                input,
            },
        )
        .await
        .unwrap();
        chat.update_schedule(|s| {
            s.tasks[0].next_run = Some((Local::now() - chrono::Duration::seconds(1)).to_rfc3339());
            Ok(())
        })
        .await
        .unwrap();
        let p = Persistence::for_test(
            &dir.path().join("search.sqlite"),
            Arc::new(TestDataProtector),
        )
        .await;
        let search =
            Arc::new(WebSearchService::new(WebSearchRepository::from_persistence(&p)).unwrap());
        chat.start_scheduler(ai, search, || {});
        let mut saw_running = false;
        let done = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let t = chat.schedules().await.unwrap().tasks.remove(0);
                saw_running |= t.running;
                if t.last_result.is_some() {
                    break t;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
        chat.shutdown();
        chat.wait_for_shutdown().await;
        server.abort();
        assert!(saw_running);
        assert_eq!(done.last_result.as_deref(), Some("已完成"));
        assert_ne!(done.conversation_id.as_deref(), Some(session.id.as_str()));
        let requests = requests.lock();
        let last = requests.last().unwrap();
        assert_eq!(last["model"], "model-two");
        assert_eq!(last["temperature"], 0.65);
        assert!(!last["tools"].to_string().contains("create_scheduled_task"));
    }
}
