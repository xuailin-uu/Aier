import { AgentActivityIcon } from "./AgentActivityIcon";
import { ChevronUp, Circle, LoaderCircle } from "lucide-react";

import { Popover, PopoverContent, PopoverTrigger } from "../../components/ui/Popover";
import type { AgentTodo } from "../../lib/ipc/bindings";

const statusLabels = { pending: "待处理", in_progress: "进行中", completed: "已完成" };

function TodoIcon({ status, running }: { status: AgentTodo["status"]; running: boolean }) {
  const Icon = status === "in_progress" ? LoaderCircle : Circle;
  return (
    <span className="ai-chat-todo-icon" aria-hidden="true">
      {status === "completed" ? <AgentActivityIcon name="approved" /> : (
        <Icon size={14} data-status={status}
          className={running && status === "in_progress" ? "is-spinning" : undefined} />
      )}
    </span>
  );
}

export function AgentTodoProgress({ todos, running, settled = false }: {
  todos: AgentTodo[];
  running: boolean;
  settled?: boolean;
}) {
  const completed = todos.filter(todo => todo.status === "completed").length;
  // Snapshots are ordered and have no item IDs or transition timestamps.
  const newestFirst = [...todos].reverse();
  const current = newestFirst.find(todo => todo.status === "in_progress")
    ?? (settled ? todos.find(todo => todo.status === "pending") : undefined)
    ?? newestFirst.find(todo => todo.status === "completed") ?? todos[0];
  if (!current) return null;

  return (
    <Popover>
      <PopoverTrigger asChild>
        <button className="ai-chat-agent-dock__progress" type="button" title={current.content}
          aria-label={`待办事项，已完成 ${completed}/${todos.length}，${statusLabels[current.status]}，${current.content}`}>
          <TodoIcon status={current.status} running={running} />
          <span className="ai-chat-agent-dock__summary">{current.content}</span>
          <span className="ai-chat-agent-dock__count">{completed}/{todos.length}</span>
          <ChevronUp aria-hidden="true" size={14} className="ai-chat-agent-dock__chevron" />
        </button>
      </PopoverTrigger>
      <PopoverContent side="top" align="end" collisionPadding={8} className="ai-chat-todo-list" aria-label="本轮待办事项">
        <header><strong>待办事项</strong><span>{completed}/{todos.length}</span></header>
        <progress aria-label="待办完成进度" max={todos.length} value={completed} />
        <ol tabIndex={0} aria-label="本轮待办">
          {todos.map((todo, index) => (
            <li key={index} data-status={todo.status}>
              <TodoIcon status={todo.status} running={running} />
              <span><span className="sr-only">{statusLabels[todo.status]}，</span>{todo.content}</span>
            </li>
          ))}
        </ol>
      </PopoverContent>
    </Popover>
  );
}
