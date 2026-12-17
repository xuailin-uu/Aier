import { Fragment, createContext, useContext, useState, type ReactElement, type ReactNode } from 'react';
import { Ellipsis, Plus } from 'lucide-react';
import {
  ContextMenu,
  ContextMenuTrigger,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
} from '../../components/ui';
import type { Group, Occ } from './model';

type Target = Group | Occ;
export type Action = {
  label: string;
  icon: ReactNode;
  run: (rect: DOMRect) => void;
  disabled?: boolean;
  destructive?: boolean;
};
export const ScheduleActions = createContext<(target: Target) => Action[]>(() => []);

function Commands({ target, context = false }: { target: Target; context?: boolean }) {
  const actions = useContext(ScheduleActions)(target);
  const Item = context ? ContextMenuItem : DropdownMenuItem;
  const Separator = context ? ContextMenuSeparator : DropdownMenuSeparator;
  return (
    <>
      {actions.map((action) => (
        <Fragment key={action.label}>
          {action.destructive && <Separator />}
          <Item
            disabled={!!action.disabled}
            variant={action.destructive ? 'destructive' : 'default'}
            onSelect={(event) => action.run((event.currentTarget as HTMLElement).getBoundingClientRect())}
          >
            {action.icon}
            {action.label}
          </Item>
        </Fragment>
      ))}
    </>
  );
}
export function RowMenu({ target, children }: { target: Target; children: ReactElement }) {
  const [open, setOpen] = useState(false);
  return (
    <ContextMenu onOpenChange={setOpen}>
      <ContextMenuTrigger asChild>{children}</ContextMenuTrigger>
      {open && (
        <ContextMenuContent className="schedule-menu">
          <Commands target={target} context />
        </ContextMenuContent>
      )}
    </ContextMenu>
  );
}

export function RowActions({ target, add }: { target: Target; add?: (() => void) | undefined }) {
  const item = 'item' in target;
  const name = item ? target.item.title : target.name;
  const [open, setOpen] = useState(false);
  return (
    <div className="schedule-row-actions">
      {add && (
        <button
          type="button"
          className="split-pane-list-action"
          title={(item ? '添加子任务 ' : '添加待办 ') + name}
          onClick={add}
        >
          <Plus size={16} />
        </button>
      )}
      <DropdownMenu open={open} onOpenChange={setOpen}>
        <DropdownMenuTrigger asChild>
          <button type="button" className="split-pane-list-action" title={'更多操作 ' + name}>
            <Ellipsis size={16} />
          </button>
        </DropdownMenuTrigger>
        {open && (
          <DropdownMenuContent className="schedule-menu" align="end">
            <Commands target={target} />
          </DropdownMenuContent>
        )}
      </DropdownMenu>
    </div>
  );
}
