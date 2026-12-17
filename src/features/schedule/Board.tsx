import { RowMenu } from './Actions';
import { ScheduleSelect } from './Fields';
import { useState, type CSSProperties } from 'react';
import { CalendarDays, Plus, Ellipsis, Trash2 } from 'lucide-react';
import { ColorChoices } from './Blossom';
import { Modal, Priority } from './Editor';
import {
  itemColor,
  allDayTask,
  today,
  boardLane,
  moveCard,
  flags,
  colors,
  defaultBoard,
  uid,
  type BoardColumn,
  type Occ,
} from './model';
import type { Screen } from './Calendar';
const levels = [3, 2, 1, 0].map((i) => ({
  id: String(i),
  name: ['无优先级', '低优先级', '中优先级', '高优先级'][i]!,
  color: flags[i]!,
}));
const cardKey = (o: Occ) => o.item.id + '-' + o.key;
export function Board(p: Screen) {
  const { board, setBoard } = p,
    byPriority = board.mode === 'priority';
  const lists = byPriority ? levels : board.columns;
  const cards = p.rows.filter((o) => p.items.includes(o.item));
  const [draft, edit] = useState<BoardColumn>();
  const [over, highlight] = useState('');
  const move = (o: Occ, id: string) => p.update(moveCard(o, board.mode, id));
  const existing = board.columns.some((c) => c.id === draft?.id);
  const valid =
    draft?.name.trim() && !board.columns.some((c) => c.id !== draft.id && c.name === draft.name.trim());
  const builtIn = defaultBoard.columns.some((c) => c.id === draft?.id);
  const locked = p.db.items.some((t) => Object.values(t.lanes || {}).some((id) => id === draft?.id));
  return (
    <>
      <div className="boardFilter">
        <span>分组</span>
        <ScheduleSelect
          label="看板分组"
          value={board.mode}
          options={[
            ['status', '列'],
            ['priority', '优先级'],
          ]}
          onChange={(mode) => setBoard({ ...board, mode: mode === 'priority' ? 'priority' : 'status' })}
        />
      </div>
      <div className="board">
        {lists.map((l) => {
          const list = cards.filter((o) => boardLane(o, board) === l.id);
          return (
            <section
              key={l.id}
              data-lane={l.id}
              className={over === l.id ? 'target' : ''}
              style={{ '--tone': l.color } as CSSProperties}
              onDragOver={(e) => {
                e.preventDefault();
                highlight(l.id);
              }}
              onDragLeave={(e) => {
                if (!e.currentTarget.contains(e.relatedTarget as Node)) highlight('');
              }}
              onDrop={(e) => {
                e.preventDefault();
                highlight('');
                const o = cards.find((x) => cardKey(x) === e.dataTransfer.getData('text/plain'));
                if (o) move(o, l.id);
              }}
            >
              <h3>
                <b>{l.name}</b>
                <small>{list.length}</small>
                <span className="spacer" />
                {!byPriority && (
                  <button title={'编辑列 ' + l.name} onClick={() => edit(l)}>
                    <Ellipsis />
                  </button>
                )}
                <button title={'在' + l.name + '中新建任务'} onClick={() => p.newCard(l.id)}>
                  <Plus />
                </button>
              </h3>
              {list.map((o) => (
                <RowMenu target={o} key={cardKey(o)}>
                  <article
                    data-entry={o.item.id}
                    className={allDayTask(o) ? 'striped' : undefined}
                    style={{ '--accent': itemColor(p.db, o.item) } as CSSProperties}
                    draggable
                    onDragStart={(e) => e.dataTransfer.setData('text/plain', cardKey(o))}
                    onDragEnd={() => highlight('')}
                  >
                    <button
                      className={'cardTitle ' + (o.status === 1 ? 'strike' : '')}
                      onClick={() => p.open(o)}
                    >
                      <span>{o.item.title}</span>
                      <Priority value={o.item.priority} marker />
                    </button>
                    <span className="boardGroup">{p.db.groups.find((g) => g.id === o.item.group)?.name}</span>
                    <div className="row">
                      <button
                        onClick={() => p.open(o)}
                        className={
                          'cardDate ' +
                          (o.status === 1 ? '' : o.status === 2 ? 'past' : o.date === today() ? 'dueNow' : '')
                        }
                      >
                        <CalendarDays size={14} />
                        {o.date ? +o.date.slice(5, 7) + '月' + +o.date.slice(-2) + '日' : '未排期'}
                      </button>
                      <div className="moveCard">
                        <ScheduleSelect
                          label={(byPriority ? '优先级 ' : '状态 ') + o.item.title}
                          value={l.id}
                          caption="移动到"
                          options={lists.map((v) => [v.id, v.name])}
                          onChange={(id) => move(o, id)}
                        />
                      </div>
                    </div>
                  </article>
                </RowMenu>
              ))}
              <button className="newCard" onClick={() => p.newCard(l.id)}>
                <Plus />
                新任务
              </button>
            </section>
          );
        })}
        {!byPriority && (
          <button className="newColumn" onClick={() => edit({ id: uid(), color: colors[0]!, name: '' })}>
            <Plus />
            添加列
          </button>
        )}
      </div>
      {draft && (
        <Modal
          title={existing ? '编辑列' : '添加列'}
          close={() => edit(undefined)}
          dirty={!!draft.name && !board.columns.includes(draft)}
          small
        >
          <form
            onSubmit={(e) => {
              e.preventDefault();
              if (!valid) return;
              const col = { ...draft, name: draft.name.trim() };
              if (
                !setBoard({
                  ...board,
                  columns: existing
                    ? board.columns.map((c) => (c.id === draft.id ? col : c))
                    : [...board.columns, col],
                })
              )
                return;
              edit(undefined);
            }}
          >
            <div className="groupForm">
              <input
                aria-label="列名称"
                maxLength={32}
                value={draft.name}
                placeholder="输入列名称"
                onChange={(e) => edit({ ...draft, name: e.target.value })}
              />
              <ColorChoices value={draft.color} onPick={(color) => edit({ ...draft, color })} />
              {!valid && draft.name && <small>名称不可重复或为空</small>}
              {existing && !builtIn && locked && <small>请先移出列中的任务</small>}
            </div>
            <footer className="dialog-actions">
              {existing && !builtIn && (
                <button
                  type="button"
                  className="red"
                  title="删除空列"
                  disabled={locked}
                  onClick={() => {
                    if (!setBoard({ ...board, columns: board.columns.filter((c) => c.id !== draft.id) }))
                      return;
                    edit(undefined);
                  }}
                >
                  <Trash2 />
                </button>
              )}
              <div className="spacer" />
              <button className="button button--secondary" type="button" onClick={() => edit(undefined)}>
                取消
              </button>
              <button disabled={!valid} className="button button--primary">
                保存
              </button>
            </footer>
          </form>
        </Modal>
      )}
    </>
  );
}
