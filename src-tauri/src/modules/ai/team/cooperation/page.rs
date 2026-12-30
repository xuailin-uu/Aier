use super::*;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub(crate) struct PageReview {
    pub(crate) files: BTreeMap<String, String>,
    pub(crate) basis: String,
    pub(crate) checks: Vec<Value>,
}

impl PageReview {
    pub(crate) fn check_request(&self, args: &Value) -> AppResult<()> {
        if self.checks.is_empty()
            || self.checks.iter().any(|check| {
                check["action"] == "check"
                    && args["operation"] == "check"
                    && check["port"] == args["port"]
                    && check["command"] == args["command"]
                    && check["path"].as_str().unwrap_or("/") == args["path"].as_str().unwrap_or("/")
                    && if check["proofGap"].is_string() {
                        args["steps"]
                            .as_array()
                            .is_some_and(|steps| steps.iter().any(|s| s["action"] == "expectText"))
                    } else {
                        check["steps"] == args["steps"]
                    }
            })
        {
            return Ok(());
        }
        Err(AppErrorDto::new(
            "ai.agent_tool_not_allowed",
            "请使用交接中的启动命令、端口和页面路径。业务补测需要可见文本断言，原操作复测须保留所有步骤。",
        ))
    }

    fn published(job: &TeamJob) -> AppResult<Self> {
        Self::from_files(routing::project_readback(job).map(|r| r.files))
    }

    pub(super) fn from_files(files: Option<BTreeMap<String, String>>) -> AppResult<Self> {
        let files = files
            .filter(|files| !files.is_empty())
            .ok_or_else(|| invalid("网页交接需要真实的写回和读回记录"))?;
        let data = serde_json::to_vec(&files).map_err(|_| invalid("无法核对交接版本"))?;
        Ok(Self {
            checks: vec![],
            files,
            basis: format!("{:x}", Sha256::digest(data)),
        })
    }
}

impl TeamTurn {
    pub(in crate::modules::ai::team) fn page_exchange(
        &self,
        job: &TeamJob,
    ) -> Option<&TeamExchange> {
        self.exchanges
            .iter()
            .find(|e| matches!(e.kind.as_str(), "verifyPage" | "recheckPage") && e.to_job == job.id)
    }

    pub(in crate::modules::ai::team) fn page_review(
        &self,
        job: &TeamJob,
    ) -> AppResult<Option<PageReview>> {
        let Some(exchange) = self.page_exchange(job) else {
            return Ok(None);
        };
        let source = self
            .jobs
            .iter()
            .find(|j| {
                j.id == exchange.from_job
                    && j.run_ids.last() == Some(&exchange.run_id)
                    && if exchange.kind == "recheckPage" {
                        j.status == "waiting" && j.member_id == job.member_id
                    } else {
                        j.status == "done" && job.depends_on.contains(&j.id)
                    }
            })
            .ok_or_else(|| invalid("原交接任务或版本已变更，未重放网页检查"))?;
        let review = if exchange.kind == "recheckPage" {
            let mut review = self.recheck_version(source)?;
            let (check, _) = routing::missing_page_check(source)
                .ok_or_else(|| invalid("原网页检查已变化，未重放操作"))?;
            review.checks =
                serde_json::from_str(&check).map_err(|_| invalid("原网页检查参数无效"))?;
            require(
                !review.checks.is_empty() && exchange.feedback == check,
                "原网页检查参数已变更",
            )?;
            review
        } else {
            PageReview::published(source)?
        };
        require(review.basis == exchange.basis, "原交接文件版本已变更")?;
        Ok(Some(review))
    }

    pub(in crate::modules::ai::team) fn hand_off_page(
        &mut self,
        index: usize,
        preferred: Option<&str>,
        check: &str,
        unavailable: bool,
    ) -> AppResult<()> {
        let job = &self.jobs[index];
        require(
            self.task_id.is_some()
                && !self.legacy
                && active(&self.status)
                && self.status != "cancelling"
                && self.project_id.is_some()
                && job.status == "done"
                && !self.is_support(job)
                && self.page_exchange(job).is_none(),
            "当前任务不能转交网页检查",
        )?;
        let run_id = job
            .run_ids
            .last()
            .filter(|id| {
                job.attempts
                    .last()
                    .is_some_and(|m| m.conversation_id == **id)
            })
            .ok_or_else(|| invalid("网页交接缺少当前执行记录"))?;
        let review = PageReview::published(job)?;
        if self.exchanges.iter().any(|e| {
            e.run_id == *run_id
                && e.from_job == job.id
                && e.kind == "verifyPage"
                && e.basis == review.basis
                && self.jobs.iter().any(|j| j.id == e.to_job)
        }) {
            return Ok(());
        }
        let mut assignee = None;
        if !unavailable && self.mode == "dispatch" {
            for member in &self.roster {
                if member.id == job.member_id
                    || member.read_only
                    || self.excluded_ids.contains(&member.id)
                    || routing::explicitly_excluded(self, member)
                    || !routing::may_request(self, member)?
                {
                    continue;
                }
                if Some(member.id.as_str()) == preferred {
                    assignee = Some(member.id.clone());
                    break;
                }
                if assignee.is_none() || member.id == self.leader_id {
                    assignee = Some(member.id.clone());
                }
            }
        }
        let version = increment(self.plan_revision)?;
        let id = uuid::Uuid::new_v4().to_string();
        let reason = if unavailable {
            "写回检查已通过。真实浏览器未测，当前隔离环境无法启动浏览器，需恢复环境后再验证。"
        } else if assignee.is_none() {
            "写回检查已通过。真实浏览器未测，当前范围缺少获准执行独立浏览器检查的其他成员。"
        } else {
            ""
        };
        self.exchanges.push(TeamExchange {
            kind: "verifyPage".into(),
            from_job: job.id.clone(),
            to_job: id.clone(),
            run_id: run_id.clone(),
            feedback: check.into(),
            basis: review.basis,
        });
        self.jobs.push(TeamJob {
            id,
            member_id: assignee.unwrap_or_else(|| job.member_id.clone()),
            goal: format!("独立验证网页，{check}"),
            acceptance: "只读核对交接版本，在隔离副本实测并给出页面断言和截图回执。".into(),
            proof: "tool".into(),
            depends_on: vec![job.id.clone()],
            status: if reason.is_empty() {
                "queued"
            } else {
                "blocked"
            }
            .into(),
            report: reason.into(),
            ..Default::default()
        });
        self.jobs[index].reply = "已写回并通过本次命令检查，浏览器验证单独记录。".into();
        self.plan_revision = version;
        Ok(())
    }
}
