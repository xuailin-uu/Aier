import { ChevronRight, Folder, Pencil, Plus, UsersRound } from "lucide-react";

import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch } from "../../../components/ui";
import type { AiChatGroup, AiModel } from "../../../lib/ipc/bindings";
import { MemberList, type TeamControls } from "./TeamDirectory";
import { MemberIdentity, Portrait } from "./TeamProfile";
import type { TeamMember, TeamRoom } from "./team-api";
import { memberOption, rosterLabel } from "./team-mentions";

type Props = TeamControls & {
  room: TeamRoom;
  models: AiModel[];
  projects?: AiChatGroup[];
  editRoom: () => void;
  editMember: (member: TeamMember) => void;
  openTasks: () => void;
  openFiles: () => void;
  openNotes: () => void;
  openUsage: () => void;
};

export function TeamRoomInfo({ room, data, act, pending, projects, editRoom, editMember, openTasks, openFiles, openNotes, openUsage }: Props) {
  const project = projects?.find(item => item.id === room.projectId);
  const members = new Map(data.members.map(member => [member.id, member]));
  const roster = room.memberIds.flatMap(id => members.get(id) ?? []);
  const fileCount = data.files.filter(file =>
    file.roomId === room.id && file.generation === room.generation && file.projectId === room.projectId,
  ).length;
  const save = (change: Pick<TeamRoom, "showNames"> | Pick<TeamRoom, "notice">) => {
    void act({ kind: "saveRoom", room: { ...room, ...change } }).catch(() => {});
  };
  return <section className="team-room-info team-scroll" aria-label="群资料">
    <div className="team-row">
      {room.avatar ? <Portrait member={room} size={29} /> : <UsersRound size={19} />}
      <strong className="team-grow team-ellipsis" title={room.name}>{room.name}</strong>
      <button type="button" className="icon-button" aria-label="编辑群组" title="编辑群组" onClick={editRoom} disabled={pending}>
        <Pencil size={16} />
      </button>
    </div>
    <p className="team-about">{room.about || "暂无群介绍"}</p>
    <p className="team-row"><Folder size={15} />
      <span className="team-ellipsis">{project?.name ?? (room.projectId ? "项目不可用" : "未关联项目")}</span>
    </p>
    <div className="team-row team-info-section">
      <strong className="team-grow">群成员 · {roster.length}</strong>
      <button type="button" className="icon-button" aria-label="添加成员" title="添加成员" onClick={editRoom} disabled={pending}>
        <Plus size={16} />
      </button>
    </div>
    <MemberList members={roster}>{member => {
      const label = memberOption(member, roster, room.showNames);
      const leader = member.id === room.leaderId;
      return <button type="button" className="team-row team-directory-entry" aria-label={leader ? label + " 主控" : label}
        onClick={() => editMember(member)} disabled={pending}>
        <MemberIdentity member={member} showName={room.showNames} label={rosterLabel(member, roster)} />
        {leader && <span className="team-leader-badge">主控</span>}
        <span className="team-grow" />
        <ChevronRight size={15} aria-hidden="true" />
      </button>;
    }}</MemberList>
    <label className="team-row team-name-setting">
      <span className="team-grow">显示智能体姓名</span>
      <Switch checked={room.showNames} aria-label="显示智能体姓名" disabled={pending}
        onCheckedChange={showNames => save({ showNames })} />
    </label>
    <div className="team-row team-info-section">
      <span className="team-grow">消息通知</span>
      <Select value={room.notice} disabled={pending} onValueChange={notice => save({ notice })}>
        <SelectTrigger aria-label="消息通知" size="sm"><SelectValue /></SelectTrigger>
        <SelectContent>
          {["仅重要消息", "全部消息", "免打扰"].map(notice => <SelectItem key={notice} value={notice}>{notice}</SelectItem>)}
        </SelectContent>
      </Select>
    </div>
    <div className="team-row team-info-links">
      <button type="button" className="team-link" onClick={openTasks}>任务记录</button>
      <button type="button" className="team-link" onClick={openFiles}>文件 · {fileCount}</button>
      <button type="button" className="team-link" onClick={openNotes}>记忆</button>
      <button type="button" className="team-link" onClick={openUsage}>群组用量</button>
    </div>
  </section>;
}
