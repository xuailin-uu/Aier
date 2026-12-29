import { UsersRound } from "lucide-react";
import { Switch } from "../../../components/ui/Switch";
import { ToggleGroup, ToggleGroupItem } from "../../../components/ui/ToggleGroup";
import type { TeamMember } from "./team-api";
import Luna from "./avatars/Luna.svg";
import Emma from "./avatars/Emma.svg";
import Chen from "./avatars/Chen.svg";
import Grace from "./avatars/Grace.svg";
import Jude from "./avatars/Jude.svg";
import Chloe from "./avatars/Chloe.svg";
import Peter from "./avatars/Peter.svg";
import Milo from "./avatars/Milo.svg";

const portraits = new Map(Object.entries({ Luna, Emma, Chen, Grace, Jude, Chloe, Peter, Milo }));
const choices = [...portraits.keys()];
// Older profiles were assigned an image by UUID using Vite's alphabetical glob order.
const legacyOrder = [...choices].sort();
const styles = ["自然均衡", "简短干练", "耐心细致", "严谨专业", "轻松活泼", "温和友善", "直率务实", "自定义"];

export function memberLabel(member: Pick<TeamMember, "name" | "position">) {
  return member.position.trim() || "未设置岗位";
}

type Identity = Pick<TeamMember, "id" | "name" | "avatar">;

function portraitOf({ id, avatar }: Pick<Identity, "id" | "avatar">) {
  if (portraits.has(avatar)) return { key: avatar, tint: choices.indexOf(avatar) % 4 };
  const index = Number.parseInt(id.slice(0, 8), 16) || 0;
  return { key: legacyOrder[index % legacyOrder.length] ?? "Luna", tint: index % 4 };
}

export function Portrait({ member, size, showName = true }: {
  member: Identity; size?: number; showName?: boolean;
}) {
  const { key, tint } = portraitOf(member);
  return <img className="team-avatar" data-tint={tint} src={portraits.get(key)}
    alt="" title={showName ? member.name : undefined} draggable={false} style={{ width: size, height: size }} />;
}

export function MemberIdentity({ member, showName = true, label = memberLabel(member) }: {
  member: TeamMember; showName?: boolean; label?: string;
}) {
  return <>
    <Portrait member={member} size={29} showName={showName} />
    <strong className="team-ellipsis">{label}</strong>
    {showName && <small className="team-ellipsis">{member.name}</small>}
  </>;
}

export function AvatarPicker({ profile, room = false, disabled, onChange }: {
  profile: Identity; room?: boolean; disabled: boolean; onChange: (avatar: string) => void;
}) {
  const current = room && !profile.avatar ? "default" : portraitOf(profile).key;
  return <ToggleGroup type="single" variant="plain" className={room ? "team-photo-options team-room-photos" : "team-photo-options"} disabled={disabled}
    aria-label={room ? "群头像" : "头像"} value={current}
    onValueChange={value => { if (value) onChange(value === "default" ? "" : value); }}>
    {room && <ToggleGroupItem value="default" aria-label="默认群头像" title="默认群头像"><UsersRound size={20} /></ToggleGroupItem>}
    {choices.map((avatar, i) => <ToggleGroupItem key={avatar} value={avatar} aria-label={`头像 ${i + 1}`}>
      <Portrait member={{ ...profile, avatar }} showName={false} />
    </ToggleGroupItem>)}
  </ToggleGroup>;
}

export function MemberProfile({ member, onChange, disabled, positionRequired }: {
  member: TeamMember; onChange: (member: TeamMember) => void; disabled: boolean; positionRequired: boolean;
}) {
  return <>
    <AvatarPicker profile={member} disabled={disabled} onChange={avatar => onChange({ ...member, avatar })} />
    <div className="team-profile-pair">
      <label className="field-label">
        <span>名称<span className="field-required" aria-hidden="true">*</span></span>
        <input autoFocus required aria-label="名称" disabled={disabled} value={member.name}
          onChange={event => onChange({ ...member, name: event.target.value })} />
      </label>
      <label className="field-label">
        <span>岗位 / 身份{positionRequired && <span className="field-required" aria-hidden="true">*</span>}</span>
        <input aria-label="岗位 / 身份" required={positionRequired} disabled={disabled} value={member.position}
          placeholder={positionRequired ? "例如，产品经理" : "留空时显示未设置岗位"}
          onChange={event => onChange({ ...member, position: event.target.value })} />
      </label>
    </div>
    <label className="field-label">职责提示词
      <textarea aria-label="职责提示词" rows={3} className="team-scroll" value={member.role} disabled={disabled}
        placeholder="描述工作范围、职责和交付要求"
        onChange={event => onChange({ ...member, role: event.target.value })} />
    </label>
    <div className="field-label">
      <span>表达风格</span>
      <ToggleGroup type="single" variant="plain" aria-label="表达风格" className="team-style-options"
        value={member.style} disabled={disabled} onValueChange={style => { if (style) onChange({ ...member, style }); }}>
        {styles.map(style => <ToggleGroupItem key={style} value={style}>{style}</ToggleGroupItem>)}
      </ToggleGroup>
    </div>
    {member.style === "自定义" && <label className="field-label">
      <span>表达习惯<span className="field-required" aria-hidden="true">*</span></span>
      <textarea required aria-label="表达习惯" rows={3} className="team-scroll" value={member.customStyle} disabled={disabled}
        onChange={event => onChange({ ...member, customStyle: event.target.value })} />
    </label>}
    <label className="team-member-field">
      <span>只读模式</span>
      <Switch aria-label="只读模式" disabled={disabled} checked={member.readOnly ?? false}
        onCheckedChange={readOnly => onChange({ ...member, readOnly })} />
    </label>
  </>;
}
