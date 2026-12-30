use super::*;
mod page;
mod recheck;
pub(crate) use page::PageReview;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TeamExchange {
    pub kind: String,
    pub from_job: String,
    pub to_job: String,
    pub run_id: String,
    pub feedback: String,
    pub basis: String,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(super) enum Request {
    Help {
        member_id: String,
    },
    VerifyPage {
        member_id: Option<String>,
        check: String,
    },
    Rework {
        job_id: String,
    },
    AwaitHandoff {
        job_id: String,
    },
}

impl TeamTurn {
    pub(super) fn is_support(&self, job: &TeamJob) -> bool {
        self.exchanges
            .iter()
            .any(|e| e.kind == "help" && e.to_job == job.id)
    }

    fn downstream(&self, job_id: &str) -> HashSet<String> {
        let mut changed = HashSet::from([job_id.to_owned()]);
        loop {
            let size = changed.len();
            for j in &self.jobs {
                if j.depends_on.iter().any(|k| changed.contains(k)) {
                    changed.insert(j.id.clone());
                }
            }
            if size == changed.len() {
                return changed;
            }
        }
    }

    pub(super) fn collaborate(&mut self, index: usize, request: Request) -> AppResult<()> {
        require(
            self.task_id.is_some()
                && !self.legacy
                && active(&self.status)
                && self.status != "cancelling",
            "原任务已停止",
        )?;
        let job = self
            .jobs
            .get(index)
            .ok_or_else(|| invalid("协作步骤已失效"))?;
        require(
            !self.is_support(job)
                && self.page_exchange(job).is_none()
                && job.status == "failed"
                && !job.reply.trim().is_empty(),
            "协作请求缺少待解决问题，或尝试重复转交",
        )?;
        let run_id = job
            .run_ids
            .last()
            .ok_or_else(|| invalid("协作请求缺少执行记录"))?
            .clone();
        require(
            !self.exchanges.iter().any(|event| event.run_id == run_id),
            "该次协作请求已经处理",
        )?;
        let feedback = job.reply.clone();
        let from_job = job.id.clone();
        let version = increment(self.plan_revision)?;
        let (kind, to_job, basis) = match request {
            Request::VerifyPage { .. } => return Err(invalid("网页检查只可在写回验收后转交")),
            Request::AwaitHandoff { job_id } => {
                let source = self
                    .jobs
                    .iter()
                    .find(|source| source.id == job_id)
                    .ok_or_else(|| invalid("请指定本次分工里已有的步骤"))?;
                require(
                    !job.depends_on.contains(&job_id)
                        && !self.downstream(&job.id).contains(&job_id),
                    "交接不能重复或形成循环依赖",
                )?;
                require(
                    source.proof != "markdown"
                        && !self.is_support(source)
                        && !matches!(source.status.as_str(), "cancelled" | "superseded")
                        && !self.excluded_ids.contains(&source.member_id),
                    "该步骤已停止或不提供可复用的交接结果",
                )?;
                let caller = &mut self.jobs[index];
                caller.depends_on.push(job_id);
                caller.status = "queued".into();
                caller.reply.clear();
                self.plan_revision = version;
                return Ok(());
            }
            Request::Help { member_id } => {
                let helper = self
                    .roster
                    .iter()
                    .find(|m| m.id == member_id)
                    .ok_or_else(|| invalid("求助成员已失效"))?;
                require(
                    helper.id != job.member_id
                        && !self.excluded_ids.contains(&member_id)
                        && !routing::explicitly_excluded(self, helper)
                        && (self.mode == "dispatch"
                            || self.jobs.iter().any(|j| j.member_id == member_id))
                        && routing::may_request(self, helper)?,
                    "求助不能超出用户指定的成员范围",
                )?;
                require(
                    !self.exchanges.iter().any(|e| {
                        e.kind == "help"
                            && e.from_job == job.id
                            && self.jobs.iter().any(|j| {
                                j.id == e.to_job && j.member_id == member_id && j.goal == feedback
                            })
                    }),
                    "已提出相同的求助，请核对现有结果",
                )?;
                let id = uuid::Uuid::new_v4().to_string();
                self.jobs.push(TeamJob {
                    id: id.clone(),
                    member_id,
                    goal: feedback.clone(),
                    acceptance: "限当前可读资料，回答具体问题并列出依据。隔离会话不可接手时指出还需交接的文件或回执，不代为执行".into(),
                    proof: "text".into(),
                    status: "queued".into(),
                    ..Default::default()
                });
                self.jobs[index].depends_on.push(id.clone());
                ("help", id, String::new())
            }
            Request::Rework { job_id } => {
                require(
                    job.depends_on.contains(&job_id),
                    "只能退回当前审核直接依赖的步骤",
                )?;
                let source = self
                    .jobs
                    .iter()
                    .find(|j| j.id == job_id && j.status == "done")
                    .ok_or_else(|| invalid("原步骤已经发生变化"))?;
                let owner = self
                    .roster
                    .iter()
                    .find(|m| m.id == source.member_id)
                    .ok_or_else(|| invalid("原交付成员已失效"))?;
                require(
                    routing::may_request(self, owner)?,
                    "退回不能超出用户指定的成员范围",
                )?;
                let basis = format!("{:x}", Sha256::digest(source.report.as_bytes()));
                require(
                    !self.exchanges.iter().any(|e| {
                        e.kind == "rework"
                            && e.from_job == job.id
                            && e.to_job == job_id
                            && (e.basis == basis || e.feedback == feedback)
                    }),
                    "相同结果或问题已退回，需核对后再继续",
                )?;
                let changed = self.downstream(&job_id);
                require(
                    !self.jobs.iter().any(|j| {
                        changed.contains(&j.id)
                            && j.id != job_id
                            && j.id != from_job
                            && !matches!(j.status.as_str(), "queued" | "blocked")
                    }),
                    "已有并行分支使用了该交付，请先核对影响范围",
                )?;
                for j in &mut self.jobs {
                    if changed.contains(&j.id) {
                        j.status = "queued".into();
                        j.report.clear();
                        j.reply.clear();
                    }
                }
                ("rework", job_id, basis)
            }
        };
        let caller = &mut self.jobs[index];
        caller.status = "queued".into();
        caller.reply.clear();
        caller.report.clear();
        self.exchanges.push(TeamExchange {
            kind: kind.into(),
            from_job,
            to_job,
            run_id,
            feedback,
            basis,
        });
        self.plan_revision = version;
        Ok(())
    }
}
