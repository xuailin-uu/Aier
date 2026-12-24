export function stripUserSkillPrefix(text: string): string {
  return text.replaceAll("$user/", "");
}

export function skillDisplayName(name: string): string {
  return stripUserSkillPrefix(name).replace(/^user\//u, "");
}

export function skillInvocationLabel(invocation: string): string {
  return skillDisplayName(invocation.replace(/^\/skill:/u, ""));
}

export function skillSourceLabel(id: string): string {
  if (id.startsWith("project/")) return "项目级";
  if (id.startsWith("user/")) return "用户级";
  return "自定义目录";
}
