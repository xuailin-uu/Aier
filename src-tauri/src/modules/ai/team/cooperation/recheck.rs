use super::*;
use crate::modules::ai::chat::{AiChatMessageStatus, AiChatRole};

impl TeamTurn {
    fn review_dependencies(&self, source: &TeamJob) -> AppResult<Vec<&TeamJob>> {
        let mut pending = source.depends_on.iter().collect::<Vec<_>>();
        let mut visited = HashSet::new();
        let mut jobs = Vec::new();
        while let Some(id) = pending.pop() {
            if !visited.insert(id) {
                continue;
            }
            let job = self
                .jobs
                .iter()
                .find(|j| j.id == *id)
                .ok_or_else(|| invalid("业务补测缺少上游分工"))?;
            let message = job
                .attempts
                .last()
                .ok_or_else(|| invalid("业务补测缺少上游回执"))?;
            require(
                job.status == "done"
                    && job.question.is_none()
                    && message.role == AiChatRole::Assistant
                    && message.status == AiChatMessageStatus::Completed
                    && message.agent_failure_code.is_none()
                    && !message.conversation_id.is_empty()
                    && job.run_ids.last() == Some(&message.conversation_id),
                "业务补测的上游执行尚未确认",
            )?;
            if message
                .tool_calls
                .iter()
                .any(|c| c.name == "project_edit" && c.parent_call_id.is_none())
            {
                require(
                    !self.is_support(job)
                        && self
                            .roster
                            .iter()
                            .any(|m| m.id == job.member_id && !m.read_only)
                        && routing::project_readbacks(job).is_some(),
                    "无法确认上游项目的写回和读回版本",
                )?;
            }
            pending.extend(&job.depends_on);
            jobs.push(job);
        }
        Ok(jobs)
    }

    pub(in crate::modules::ai::team) fn recheck_runs(
        &self,
        exchange: &TeamExchange,
    ) -> AppResult<Vec<String>> {
        let mut runs = vec![exchange.run_id.clone()];
        if let Some(source) = self.jobs.iter().find(|j| j.id == exchange.from_job)
            && matches!(source.proof.as_str(), "business" | "businessRestart")
        {
            runs.extend(
                self.review_dependencies(source)?
                    .into_iter()
                    .filter_map(|j| j.run_ids.last().cloned()),
            );
        }
        Ok(runs)
    }

    pub(super) fn recheck_version(&self, source: &TeamJob) -> AppResult<PageReview> {
        if !matches!(source.proof.as_str(), "business" | "businessRestart") {
            return PageReview::from_files(routing::published_project_files(source));
        }
        let jobs = self.review_dependencies(source)?;
        let versions = delivery::project_files(self, &jobs);
        require(
            versions.uncertain.is_empty() && versions.pending.is_empty(),
            "上游项目版本不明确，未自动补测",
        )?;
        let files = versions
            .accepted
            .into_iter()
            .map(|(path, (_, digest))| (path, digest))
            .collect();
        let mut review = PageReview::from_files(Some(files))?;
        let runs = jobs
            .iter()
            .map(|j| (&j.id, j.run_ids.last()))
            .collect::<Vec<_>>();
        let data = serde_json::to_vec(&(&self.project_id, &source.member_id, runs, &review.files))
            .map_err(|_| invalid("无法核对上游版本"))?;
        review.basis = format!("{:x}", Sha256::digest(data));
        Ok(review)
    }

    // The writer keeps the original run and publication. Only the isolated check
    // gets a new run, so neither a wakeup nor a retry can republish the files.
    pub(in crate::modules::ai::team) fn request_page_recheck(&mut self, index: usize) {
        let job = &self.jobs[index];
        if job.status != "failed"
            || self.legacy
            || !active(&self.status)
            || self.status == "cancelling"
            || self.task_id.is_none()
            || self.project_id.is_none()
            || !matches!(self.mode.as_str(), "dispatch" | "selected")
            || job.question.is_some()
            || self.is_support(job)
            || self.page_exchange(job).is_some()
            || self.excluded_ids.contains(&job.member_id)
        {
            return;
        }
        let Some(run_id) = job.run_ids.last().filter(|run| {
            !run.is_empty()
                && job
                    .attempts
                    .last()
                    .is_some_and(|m| m.conversation_id == **run)
        }) else {
            return;
        };
        if self.exchanges.iter().any(|e| e.run_id == *run_id)
            || !self.roster.iter().any(|m| {
                m.id == job.member_id
                    && !m.read_only
                    && !routing::explicitly_excluded(self, m)
                    && routing::may_request(self, m).unwrap_or(false)
            })
        {
            return;
        }
        let Some((check, _)) = routing::missing_page_check(job) else {
            return;
        };
        let Ok(review) = self.recheck_version(job) else {
            return;
        };
        let Ok(version) = increment(self.plan_revision) else {
            return;
        };
        let id = uuid::Uuid::new_v4().to_string();
        self.exchanges.push(TeamExchange {
            kind: "recheckPage".into(),
            from_job: job.id.clone(),
            to_job: id.clone(),
            run_id: run_id.clone(),
            feedback: check,
            basis: review.basis,
        });
        let acceptance = if matches!(job.proof.as_str(), "business" | "businessRestart") {
            format!(
                "原验收标准为「{}」。仅在已读回的项目隔离副本用 web_preview 的 check 补齐 collaboration.feedback 中的 proofGap。原 command、port、path 必须保持不变，可围绕缺项重新设计操作和 expectText 断言，对照同一业务写入前后及 reload 后的值。{}proofGap、missingChecks 和 projectBasis 只用于说明，不传给工具。若有 missingChecks，回执须逐项填写 checks 数组，每项的 item 为原缺项名、callId 为本次走查调用 ID、step 为该项写入后首次可见变化的 expectText 序号，从 1 开始。无命名缺项可省略 checks。禁止改代码或写回。只引用本轮实测回执，无法核实的项目写入 blocker。",
                job.acceptance,
                if job.proof == "businessRestart" {
                    "还须 restart 后再次核对同一值。"
                } else {
                    ""
                }
            )
        } else {
            "只在已写回版本的隔离副本上，逐项使用 collaboration 中 feedback 数组里的原参数执行 web_preview。禁止修改、写回或改用其他操作。报告实际通过的断言以及仍未通过的项目。".into()
        };
        self.jobs.push(TeamJob {
            id,
            member_id: job.member_id.clone(),
            goal: format!("补测「{}」尚未确认的页面操作", job.goal),
            acceptance,
            proof: "tool".into(),
            status: "queued".into(),
            ..Default::default()
        });
        self.jobs[index].status = "waiting".into();
        self.jobs[index].report = "等待原成员在已读回的项目版本上补测网页。".into();
        self.plan_revision = version;
    }

    pub(in crate::modules::ai::team) fn settle_page_recheck(&mut self, index: usize) {
        let review = &self.jobs[index];
        let Some(exchange) = self
            .page_exchange(review)
            .filter(|e| e.kind == "recheckPage")
        else {
            return;
        };
        let Some(source) = self.jobs.iter().position(|j| {
            j.id == exchange.from_job
                && j.run_ids.last() == Some(&exchange.run_id)
                && j.status == "waiting"
        }) else {
            return;
        };
        let original = &self.jobs[source];
        if review.status == "done" {
            if routing::fulfilled_page_check(original, review, &exchange.basis)
                && let Some((_, summary)) = routing::missing_page_check(original)
            {
                let report = format!("{summary}\n网页补测结果：{}", review.report);
                self.jobs[source].report = report;
                self.jobs[source].status = "done".into();
                return;
            }
            self.jobs[index].status = "failed".into();
            self.jobs[index].reply.clear();
            self.jobs[index].report = "本次网页检查未覆盖原操作和断言，未通过复核。".into();
        }
        self.jobs[source].status = match self.jobs[index].status.as_str() {
            "cancelled" => "cancelled",
            "interrupted" => "interrupted",
            _ => "failed",
        }
        .into();
        self.jobs[source].report = format!("网页补测未通过。{}", self.jobs[index].report);
    }

    pub(in crate::modules::ai::team) fn page_recheck_target(&self, job: &TeamJob) -> Option<usize> {
        let exchange = self.exchanges.iter().find(|e| {
            e.kind == "recheckPage" && e.from_job == job.id && job.run_ids.last() == Some(&e.run_id)
        })?;
        self.jobs.iter().position(|j| j.id == exchange.to_job)
    }

    // A user may resume the whole plan or retry either displayed step. A queued
    // recheck replaces the writer in all three cases.
    pub(in crate::modules::ai::team) fn resume_page_rechecks(&mut self) {
        for exchange in self.exchanges.iter().filter(|e| e.kind == "recheckPage") {
            if self
                .jobs
                .iter()
                .any(|j| j.id == exchange.to_job && j.status == "queued")
                && let Some(job) = self.jobs.iter_mut().find(|j| {
                    j.id == exchange.from_job
                        && j.run_ids.last() == Some(&exchange.run_id)
                        && matches!(j.status.as_str(), "queued" | "failed" | "cancelled")
                })
            {
                job.status = "waiting".into();
                job.report = "等待原成员在已读回的项目版本上补测网页。".into();
            }
        }
    }

    // A restart may continue unstarted work only when every started operation
    // has a terminal receipt. Never retry an in-flight step from a snapshot.
    pub(in crate::modules::ai::team) fn can_resume_page_recheck(&self) -> bool {
        !self.paused
            && self.status == "running"
            && self
                .jobs
                .iter()
                .any(|j| self.page_recheck_target(j).is_some())
            && self.jobs.iter().any(|j| j.status == "queued")
            && self.jobs.iter().all(|j| {
                j.question.is_none()
                    && match j.status.as_str() {
                        "queued" => j.run_ids.is_empty(),
                        "done" => j.attempts.last().is_some_and(|m| {
                            j.run_ids.last() == Some(&m.conversation_id)
                                && m.status == AiChatMessageStatus::Completed
                                && m.agent_failure_code.is_none()
                        }),
                        "waiting" => self.page_recheck_target(j).is_some_and(|i| {
                            self.jobs[i].status == "queued"
                                && self.page_review(&self.jobs[i]).is_ok()
                        }),
                        _ => false,
                    }
            })
    }
}
