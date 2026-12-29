use super::*;
use serde_json::json;

struct ConversationContext {
    lines: Vec<String>,
    included: Vec<String>,
    references: Vec<String>,
}

impl TeamState {
    pub(super) fn retire_note_context(&mut self, id: &str) {
        let Some(note) = self.notes.iter_mut().find(|n| n.id == id) else {
            return;
        };
        let mut retired: HashSet<String> = std::mem::take(&mut note.retired_sources)
            .into_iter()
            .collect();
        retired.extend(note.source_id.iter().cloned());
        retired.extend(note.history.iter().filter_map(|v| v.source_id.clone()));
        let withheld = note.deleted
            || note
                .history
                .last()
                .is_some_and(|v| v.conflict_with.is_some());
        let obsolete = |body: &str| {
            note.history
                .iter()
                .rev()
                .skip(usize::from(!withheld))
                .any(|v| !v.text.is_empty() && body.contains(&v.text))
        };
        for message in &self.messages {
            if message.room_id == note.room_id
                && message.generation == note.generation
                && obsolete(&message.body)
            {
                retired.insert(message.id.clone());
            }
        }
        let prefix = format!("note:{}:", note.id);
        let mut tasks = HashSet::new();
        for t in &self.turns {
            if t.room_id != note.room_id || t.generation != note.generation {
                continue;
            }
            let in_flight =
                active(&t.status) && t.consumed_notes.iter().any(|key| key.starts_with(&prefix));
            if in_flight
                || (note.task_id.is_some() && t.task_id == note.task_id)
                || obsolete(&t.title)
                || t.jobs.iter().any(|j| {
                    obsolete(&j.goal)
                        || obsolete(&j.reply)
                        || obsolete(&j.report)
                        || obsolete(&j.acceptance)
                })
            {
                retired.insert(t.source_id.clone());
            }
            if retired.contains(&t.source_id) {
                tasks.extend(t.task_id.iter().cloned());
            }
        }
        for t in &mut self.turns {
            if t.room_id == note.room_id && t.generation == note.generation {
                t.history.clear();
                t.consumed_notes.retain(|key| !key.starts_with(&prefix));
                t.context_ids.retain(|id| !retired.contains(id));
                t.context_refs
                    .retain(|id| !id.starts_with(&prefix) && !tasks.contains(id));
            }
        }
        note.retired_sources = retired.into_iter().collect();
        note.retired_sources.sort_unstable();
        if note.deleted {
            note.history.clear();
        }
    }

    fn context_for(&self, turn: &TeamTurn) -> ConversationContext {
        let mut result = ConversationContext {
            lines: vec![],
            included: vec![],
            references: vec![],
        };
        let Some(room) = self.rooms.iter().find(|r| {
            r.id == turn.room_id
                && r.generation == turn.generation
                && r.project_id == turn.project_id
        }) else {
            return result;
        };
        let same_scope = |t: &&TeamTurn| {
            t.room_id == turn.room_id
                && t.generation == turn.generation
                && t.project_id == turn.project_id
        };
        let previous: HashMap<_, _> = self
            .turns
            .iter()
            .filter(same_scope)
            .map(|t| (t.id.as_str(), t))
            .collect();
        let mut suppressed = HashSet::new();
        for n in self
            .notes
            .iter()
            .filter(|n| n.room_id == room.id && n.generation == room.generation)
        {
            suppressed.extend(n.retired_sources.iter().map(String::as_str));
            if n.deleted
                || n.history
                    .last()
                    .is_some_and(|r| r.conflict_with.is_some() || r.manual && r.version > 1)
            {
                suppressed.extend(n.source_id.as_deref());
            }
        }
        let restricted: HashSet<_> = previous
            .values()
            .filter(|t| notes::restricted(&t.text))
            .map(|t| t.source_id.as_str())
            .collect();
        suppressed.extend(restricted.iter().copied());
        let available = |m: &&TeamMessage| {
            if m.room_id != turn.room_id
                || m.generation != turn.generation
                || m.id == turn.source_id
            {
                return false;
            }
            let Some(owner) = previous.get(m.turn_id.as_str()) else {
                return false;
            };
            if owner.legacy
                && owner.mode == "selected"
                && (turn.mentions.is_empty()
                    || !turn
                        .mentions
                        .iter()
                        .all(|id| owner.jobs.iter().any(|j| j.member_id == *id)))
            {
                return false;
            }
            !suppressed.contains(owner.source_id.as_str()) && !suppressed.contains(m.id.as_str())
        };
        let records: Vec<_> = self.messages.iter().filter(available).collect();
        let mut quote = turn.quote_id.as_deref();
        let mut chain = HashSet::new();
        while let Some(id) = quote {
            if !chain.insert(id) {
                break;
            }
            quote = records
                .iter()
                .find(|m| m.id == id)
                .and_then(|m| m.quote_id.as_deref());
        }
        if !room.about.trim().is_empty() {
            result.lines.push(
                json!({"room":room.name,"about":room.about,"version":room.version}).to_string(),
            );
        }
        for (key, text) in self.shared_notes(turn, &suppressed, &restricted) {
            result.references.push(key);
            result.lines.push(text);
        }
        let indexed: HashMap<_, _> = self
            .files
            .iter()
            .filter(|f| f.room_id == room.id && f.generation == room.generation)
            .map(|f| (f.id.as_str(), f))
            .collect();
        let files = |ids: &[String]| {
            ids.iter().map(|id|match indexed.get(id.as_str()){
            Some(f)=>json!({"id":id,"version":f.version,"name":f.name,"source":f.source,"readAs":f.model_input}),
            None=>json!({"id":id,"unavailable":true}),
        }).collect::<Vec<_>>()
        };
        for m in records {
            if m.turn_id == turn.id {
                continue;
            }
            result.included.push(m.id.clone());
            result.lines.push(json!({"id":m.id,"seq":m.seq,"quoted":chain.contains(m.id.as_str()),
                "author":m.author.as_ref().map(|a|json!({"memberId":a.id,"name":a.name,"position":a.position})).unwrap_or(json!("用户")),
                "body":m.body,"replyTo":m.quote_id,"tasks":m.task_ids,"files":files(&m.file_ids)}).to_string());
        }
        if !turn.file_ids.is_empty() || turn.quote_file_id.is_some() {
            result.lines.push(
                json!({"currentFiles":files(&turn.file_ids),"quotedFile":turn.quote_file_id})
                    .to_string(),
            );
        }
        let mut latest = HashSet::new();
        for t in self.turns.iter().rev().filter(same_scope) {
            let Some(id) = &t.task_id else {
                continue;
            };
            if (t.legacy && t.mode == "selected")
                || !latest.insert(id)
                || t.id == turn.id
                || suppressed.contains(t.source_id.as_str())
            {
                continue;
            }
            let steps=t.jobs.iter().map(|j|json!({"id":j.id,"owner":j.member_id,"goal":j.goal,"acceptance":j.acceptance,"proof":j.proof,"status":j.status,"dependencies":j.depends_on,
                "result":if j.status=="done"{j.reply.as_str()}else{""}})).collect::<Vec<_>>();
            result.references.push(id.clone());
            result.lines.push(json!({"taskId":id,"version":t.plan_revision,"title":t.title,"source":t.source_id,
                "steps":steps,"status":t.status,"accepted":t.jobs.iter().filter(|j|j.status=="done").count(),"total":t.jobs.len()}).to_string());
        }
        result
    }

    pub(super) fn prepare_context(&self, turn: &mut TeamTurn) {
        let context = self.context_for(turn);
        turn.history = context.lines;
        turn.context_ids = context.included;
        turn.context_refs = context.references;
    }

    pub(super) fn refresh_context(&mut self, id: &str) -> AppResult<()> {
        let context = self.context_for(self.turn(id)?);
        let turn = self.turn_mut(id)?;
        turn.history = context.lines;
        turn.context_ids = context.included;
        turn.context_refs = context.references;
        Ok(())
    }
}
