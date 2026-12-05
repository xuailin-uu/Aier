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
} else if (process.argv[2] === "--toolbox-install") {
  await install(JSON.parse(process.argv[3]));
} else {
  await import("skills/bin/cli.mjs");
}

async function install({ source, name, manifestName = name, agents, global, copy, localFile, staged }) {
  const { installSkills } = await import("skills");
  const { downloadSource, cleanupTempDir } =
    await import("toolbox-skills-upstream");
  let downloaded;
  try {
    if (localFile) {
      const { readFile } = await import("node:fs/promises");
      const bytes = await readFile(source);
      downloaded = await downloadSource("data:application/octet-stream;base64," + bytes.toString("base64"));
      source = downloaded.rootDir;
    }
    let ref;
    if (/^(git|ssh):\/\//.test(source)) {
      const url = new URL(source);
      if (url.hash) {
        // The SDK recognizes commit fragments on hosted URLs and .git HTTP URLs.
        // Supply a ref explicitly for Git protocol and generic SSH repository URLs.
        ref = decodeURIComponent(url.hash.slice(1).split("@", 1)[0]) || undefined;
        url.hash = "";
        source = url.href;
      }
    }
    const result = await installSkills(source, {
      ref,
      skills: [manifestName],
      ...(manifestName !== name && { rename: { [manifestName]: name } }),
      agents,
      scope: global ? "global" : "project",
      mode: copy ? "copy" : "auto",
      duplicates: "error",
      symlinks: "reject",
      telemetry: false,
      lockfile: !staged,
    });
    if (!result.installed.length || result.failed.length || result.skipped.length) {
      process.exitCode = 1;
    }
    process.stdout.write(JSON.stringify({
      installed: result.installed.map(({ agent, mode, path }) => ({ agent, mode, path })),
      failed: result.failed,
      skipped: result.skipped,
    }));
  } catch (error) {
    process.stderr.write(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  } finally {
    if (downloaded) await cleanupTempDir(downloaded.tempDir);
  }
}
