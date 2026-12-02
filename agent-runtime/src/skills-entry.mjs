// Separate host-owned process, pinned together with the shipped Vercel CLI.
if (process.argv[2] === "--toolbox-targets") {
  const { getSupportedAgents, version } = await import("skills");
  const { getInstallPath } = await import("toolbox-skills-upstream");
  const { dirname } = await import("node:path");
  const agents = getSupportedAgents().map(agent => ({
    id: agent.id,
    projectSkillsDir: dirname(getInstallPath("toolbox-skill-target", agent.id)),
    globalSkillsDir: agent.globalSkillsDir && dirname(getInstallPath("toolbox-skill-target", agent.id, { global: true })),
  }));
  process.stdout.write(JSON.stringify({ version, agents }));
} else {
  await import("skills/bin/cli.mjs");
}
