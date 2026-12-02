"""Trusted WSL worker for the selected worktree. The request contains no shell text."""

import hashlib
import json
import os
from pathlib import Path
import pwd
import re
import selectors
import signal
import stat
import subprocess
import sys
import tempfile
import time


class Rejected(Exception):
    pass


GIT = "/usr/bin/git"
GH = "/usr/bin/gh"
LIMIT = 48 * 1024
REPO = r"([A-Za-z0-9][A-Za-z0-9-]*)/([A-Za-z0-9_.-]+?)"
OID = r"(?:[a-f0-9]{40}|[a-f0-9]{64})"
ENV = {
    "PATH": "/usr/bin:/bin",
    "HOME": pwd.getpwuid(os.getuid()).pw_dir,
    "LANG": "C.UTF-8",
    "LC_ALL": "C.UTF-8",
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_CONFIG_GLOBAL": "/dev/null",
    "GIT_TERMINAL_PROMPT": "0",
    "GIT_OPTIONAL_LOCKS": "0",
    "GIT_ATTR_NOSYSTEM": "1",
    "GIT_NO_REPLACE_OBJECTS": "1",
    "GH_PROMPT_DISABLED": "1",
    "GH_HOST": "github.com",
    "GH_NO_UPDATE_NOTIFIER": "1",
}


def run(argv, root, deadline, env=ENV):
    output = bytearray()
    truncated = False
    with subprocess.Popen(argv, cwd=root, env=env, start_new_session=True,
                          stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as child, selectors.DefaultSelector() as io:
        io.register(sys.stdin.buffer, selectors.EVENT_READ, "host")
        io.register(child.stdout, selectors.EVENT_READ, "process")
        try:
            while True:
                remaining = deadline - time.monotonic()
                ready = io.select(remaining) if remaining > 0 else []
                if not ready:
                    raise Rejected("timeout")
                for key, _ in ready:
                    if key.data == "host":
                        raise Rejected("cancelled")
                    chunk = os.read(child.stdout.fileno(), 8192)
                    if not chunk:
                        return child.wait(timeout=max(0.01, remaining)), bytes(output), truncated
                    available = LIMIT - len(output)
                    output.extend(chunk[:available])
                    truncated |= len(chunk) > available
        finally:
            # Includes Git's transport and credential-helper children.
            if child.returncode is None:
                try:
                    os.killpg(child.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                child.wait()


def github_repo(url):
    found = re.fullmatch(
        rf"(?:https://github\.com/|ssh://git@github\.com/|git@github\.com:){REPO}(?:\.git)?/?",
        url, flags=re.IGNORECASE,
    )
    if not found or found[2] in (".", ".."):
        return None
    return "/".join(found.groups())


def metadata(root):
    dot_git = root / ".git"
    if dot_git.is_symlink() or (dot_git.exists() and not dot_git.is_dir()):
        raise Rejected("external_metadata")
    if not dot_git.exists():
        return False
    # A linked worktree, redirected object database or linked index leaves the approved root.
    for name in ("config", "HEAD", "index", "shallow", "packed-refs"):
        target = dot_git / name
        if target.is_symlink() or (target.exists() and not target.is_file()):
            raise Rejected("external_metadata")
    for name in ("refs", "objects", "logs", "info"):
        target = dot_git / name
        if target.is_symlink() or (target.exists() and not target.is_dir()):
            raise Rejected("external_metadata")
    for name in ("commondir", "gitdir", "objects/info/alternates", "objects/info/http-alternates"):
        if os.path.lexists(dot_git / name):
            raise Rejected("external_metadata")
    count = 0
    for name in ("refs", "objects", "logs", "info"):
        for directory, dirs, files in os.walk(dot_git / name):
            for leaf in dirs + files:
                count += 1
                if count > 100_000:
                    raise Rejected("output_limit")
                if (Path(directory) / leaf).is_symlink():
                    raise Rejected("external_metadata")
    return True


def config_allowed(key):
    if key in (
        "core.repositoryformatversion", "core.filemode", "core.bare", "core.logallrefupdates",
        "core.ignorecase", "core.precomposeunicode", "core.symlinks", "core.autocrlf", "core.eol",
        "core.safecrlf", "core.longpaths", "core.hookspath", "core.fsmonitor", "core.untrackedcache",
        "user.name", "user.email", "user.signingkey", "commit.gpgsign", "tag.gpgsign", "extensions.objectformat",
        "push.default", "fetch.prune", "pull.rebase", "init.defaultbranch", "remote.pushdefault",
    ):
        return True
    return re.fullmatch(r"(remote\..+\.(url|pushurl|fetch)|branch\..+\.(remote|merge|rebase))", key) is not None


def worktree(request, root, deadline):
    action = request["action"]
    existing = metadata(root)
    git_env = dict(ENV, GIT_CEILING_DIRECTORIES=str(root.parent), GIT_LITERAL_PATHSPECS="1")

    def git(*args, permit_failure=False, receive_bytes=False, env=git_env):
        result, output, truncated = run([
            GIT, "-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false",
            "-c", "core.untrackedCache=false", "-c", "gc.auto=0", "-c", "maintenance.auto=false",
            "-c", "commit.gpgSign=false", "-c", "core.attributesFile=/dev/null",
            "-c", "core.excludesFile=/dev/null", "-c", "core.quotePath=false",
            "-c", "core.pager=cat", *args,
        ], root, deadline, env)
        if result and not permit_failure:
            raise Rejected("git_failed")
        if receive_bytes:
            if truncated:
                raise Rejected("output_limit")
            return output
        return result, output.decode("utf-8", errors="replace").rstrip("\n"), truncated

    config_files = [name for name in (".gitignore", ".gitattributes", ".gitmodules") if (root / name).is_file()]
    if not existing:
        if action == "status":
            return {"kind": "directory", "gitFiles": config_files}
        if action != "init":
            raise Rejected("not_repository")
        if not root.parent.is_dir() or any(os.path.lexists(parent / ".git") for parent in root.parents):
            raise Rejected("parent_repository")
        git("init", "--template=", "--initial-branch=" + request["branch"])
        return {"kind": "initialized", "branch": request["branch"]}
    if action == "init":
        raise Rejected("already_repository")

    entries = git("config", "--local", "--no-includes", "--null", "--list", receive_bytes=True)
    config = {}
    for entry in entries.decode("utf-8").split("\0"):
        if entry:
            key, _, value = entry.partition("\n")
            if not config_allowed(key):
                raise Rejected("unsupported_config")
            config.setdefault(key, []).append(value)
    if git("rev-parse", "--is-inside-work-tree")[1] != "true":
        raise Rejected("not_repository")
    branch_ref = git("symbolic-ref", "--quiet", "HEAD", permit_failure=True)[1]
    branch = branch_ref.removeprefix("refs/heads/") if branch_ref.startswith("refs/heads/") else None
    head = git("rev-parse", "--verify", "HEAD", permit_failure=True)[1] or None
    if head and not re.fullmatch(OID, head):
        raise Rejected("invalid_head")
    staged = git("diff", "--cached", "--name-only", "-z", "--no-renames", receive_bytes=True)
    index = root / ".git/index"
    digest = hashlib.sha256()
    index_contents = bytearray()
    if index.exists():
        if not stat.S_ISREG(index.stat().st_mode) or index.stat().st_size > 64 * 1024 * 1024:
            raise Rejected("unsupported_index")
        with index.open("rb") as stream:
            for block in iter(lambda: stream.read(65536), b""):
                if time.monotonic() > deadline:
                    raise Rejected("timeout")
                digest.update(block)
                if action == "commit":
                    index_contents.extend(block)
    digest.update(json.dumps([head, branch]).encode())
    state = digest.hexdigest()
    remotes = {}
    for key, values in config.items():
        if key.startswith("remote.") and key.endswith(".url"):
            name = key[7:-4]
            pushes = config.get(f"remote.{name}.pushurl", values)
            remotes[name] = {
                "github": github_repo(values[0]) if len(values) == 1 else None,
                "pushGithub": github_repo(pushes[0]) if len(pushes) == 1 else None,
            }
    if action == "status":
        _, status, truncated = git("status", "--porcelain=v1", "--untracked-files=normal", "--ignore-submodules=all")
        return {"kind": "repository", "branch": branch, "head": head, "state": state,
                "staged": [os.fsdecode(p) for p in staged.split(b"\0") if p],
                "upstream": git("rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}", permit_failure=True)[1] or None,
                "remotes": remotes, "status": status, "truncated": truncated, "gitFiles": config_files}
    if action == "log":
        _, output, truncated = git("log", "--format=%H %s", "-n", str(request["limit"]), "--",
                                    *request.get("paths", [])) if head else (0, "", False)
        return {"history": output, "truncated": truncated}
    if action in ("diff", "show"):
        if action == "show":
            if git("cat-file", "-t", request["head"], permit_failure=True)[1] != "commit":
                raise Rejected("invalid_head")
            args = ["show", "--format=%H%n%s%n%b", request["head"]]
        else:
            args = ["diff", "--cached"] if request["staged"] else ["diff"]
        paths = [":(literal)" + path for path in request.get("paths", [])]
        excluded = [":(exclude,glob,icase)**/" + pattern for pattern in (
            ".env", ".env.*", ".ssh/**", "node_modules/**", ".venv/**",
            "id_rsa", "id_ed25519", "*.pem", "*.key", "*.p12", "*.pfx",
        )]
        diff_env = dict(git_env, GIT_LITERAL_PATHSPECS="0")
        _, output, truncated = git("--no-pager", *args, "--no-ext-diff", "--no-textconv", "--ignore-submodules=all",
                                   "--", *paths, *excluded, env=diff_env)
        return {"diff": output, "truncated": truncated}
    if action == "remoteRead":
        target = remotes.get(request["remote"], {}).get("github")
        if not target or target.lower() != request["repository"].lower():
            raise Rejected("remote_changed")
        if gh_login(root, deadline) != request["account"]:
            raise Rejected("account_changed")
        return remote_read(root, deadline, target, request)
    if state != request["expectedState"]:
        raise Rejected("state_changed")
    if action == "stage":
        # Literal paths only and no directory-wide add. Already staged paths require separate handling.
        paths = request["paths"]
        if set(map(os.fsencode, paths)).intersection(staged.split(b"\0")):
            raise Rejected("staged_overlap")
        for name in paths:
            target = root / name
            if target.is_symlink() or target.is_dir() or any(
                part.is_symlink() for part in target.parents if part != root and root in part.parents
            ):
                raise Rejected("invalid_path")
        git("add", "--", *paths)
        return {"kind": "staged", "paths": paths}
    if action == "commit":
        if not branch or any((root / ".git" / name).exists() for name in (
            "MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply", "sequencer",
        )):
            raise Rejected("operation_in_progress")
        global_env = dict(git_env)
        global_env.pop("GIT_CONFIG_GLOBAL")
        local_signing = git("config", "--local", "--no-includes", "--type=bool", "--get",
                            "commit.gpgsign", permit_failure=True)
        global_signing = git("config", "--global", "--no-includes", "--type=bool", "--get",
                             "commit.gpgsign", permit_failure=True, env=global_env)
        if (local_signing[1] or global_signing[1]) == "true":
            raise Rejected("signing_required")
        identity = []
        for key in ("user.name", "user.email"):
            if key not in config:
                value = git("config", "--global", "--no-includes", "--get", key,
                            permit_failure=True, env=global_env)[1]
                if not value:
                    raise Rejected("identity_required")
                identity += ["-c", key + "=" + value]
        if not index_contents:
            raise Rejected("other_staged_changes")
        with tempfile.TemporaryDirectory(prefix="toolbox-index-", dir=root / ".git") as temp:
            snapshot = Path(temp) / "index"
            snapshot.write_bytes(index_contents)
            commit_env = dict(git_env, GIT_INDEX_FILE=str(snapshot))
            # Resolve the approved index against the observed commit, independent
            # of concurrent staging or a change of the checked-out branch.
            if head:
                selected = git("diff", "--cached", "--name-only", "-z", "--no-renames",
                               head, receive_bytes=True, env=commit_env)
            else:
                selected = git("ls-files", "-z", receive_bytes=True, env=commit_env)
            if set(map(os.fsencode, request["paths"])) != set(selected.split(b"\0")) - {b""}:
                raise Rejected("other_staged_changes")
            tree = git("write-tree", env=commit_env)[1]
            parents = ["-p", head] if head else []
            commit = git(*identity, "commit-tree", tree, *parents, "-m", request["message"])[1]
            if not re.fullmatch(OID, commit):
                raise Rejected("invalid_head")
            git("update-ref", "--no-deref", "-m", "commit: " + request["message"].splitlines()[0],
                "refs/heads/" + branch, commit, head or "0" * len(commit))
        return {"kind": "committed", "branch": branch, "head": commit, "parent": head}
    if action == "addRemote":
        name, repo = request["remote"], request["repository"]
        if name in remotes:
            raise Rejected("remote_exists")
        git("remote", "add", name, f"https://github.com/{repo}.git")
        return {"kind": "remoteAdded", "remote": name, "repository": repo}
    if action == "push":
        name, repo = request["remote"], request["repository"]
        target = remotes.get(name, {}).get("pushGithub")
        if not target or target.lower() != repo.lower() or head != request["head"] or branch != request["branch"]:
            raise Rejected("remote_changed")
        if gh_login(root, deadline) != request["account"]:
            raise Rejected("account_changed")
        # Use the approved host and repository explicitly, without remote refspecs or URL rewrites.
        url = f"https://github.com/{repo}.git"
        helper = "credential.https://github.com.helper=!/usr/bin/gh auth git-credential"
        secure = ("-c", "credential.helper=", "-c", helper, "-c", "http.followRedirects=false",
                  "-c", "protocol.allow=never", "-c", "protocol.https.allow=always")
        ref = "refs/heads/" + branch
        result, _, _ = git(*secure, "push", "--porcelain", "--no-verify", "--", url, head + ":" + ref,
                           permit_failure=True)
        _, observed, _ = git(*secure, "ls-remote", "--exit-code", "--", url, ref, permit_failure=True)
        if observed == f"{head}\t{ref}":
            return {"kind": "pushed", "repository": repo, "branch": branch, "head": head,
                    "account": request["account"]}
        raise Rejected("push_unverified" if result == 0 or not observed else "push_rejected")
    raise Rejected("invalid")


def gh_login(root, deadline):
    if not Path(GH).is_file():
        raise Rejected("gh_missing")
    code, output, truncated = run([GH, "api", "--hostname", "github.com", "user", "--jq", ".login"],
                                  root, deadline)
    login = output.decode("ascii", errors="replace").strip()
    if code or truncated or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9-]{0,38}", login):
        raise Rejected("gh_auth_unverified")
    return login


def remote_read(root, deadline, repo, request):
    resource = request["resource"]
    number = request.get("number")
    sha = request.get("head")
    routes = {
        "pullRequests": ("pulls?state=open&per_page=20", "[.[] | {number,title,html_url,draft,head:{ref:.head.ref,sha:.head.sha},base:.base.ref}]"),
        "pullRequest": (f"pulls/{number}", "{number,title,state,html_url,draft,merged,mergeable,mergeable_state,head:{ref:.head.ref,sha:.head.sha},base:.base.ref,body:(.body // \"\" | .[0:4000])}"),
        "issue": (f"issues/{number}", "{number,title,state,html_url,body:(.body // \"\" | .[0:4000])}"),
        "issueComments": (f"issues/{number}/comments?per_page=20", "[.[] | {html_url,author:.user.login,body:(.body // \"\" | .[0:1000])}]"),
        "reviews": (f"pulls/{number}/reviews?per_page=20", "[.[] | {html_url,author:.user.login,state,commit_id,submitted_at}]"),
        "checks": (f"commits/{sha}/check-runs?per_page=20", "{total_count,check_runs:[.check_runs[] | {name,status,conclusion,details_url,head_sha}]}"),
    }
    path, projection = routes[resource]
    result, output, truncated = run([GH, "api", "--hostname", "github.com", "--method", "GET",
                                    f"repos/{repo}/{path}", "--jq", projection], root, deadline)
    if result:
        raise Rejected("gh_read_failed")
    if truncated:
        raise Rejected("output_limit")
    return {"source": "gh", "repository": repo, "data": json.loads(output)}


def main():
    request = json.loads(sys.stdin.buffer.readline(65537))
    deadline = time.monotonic() + (35 if request["action"] == "push" else 10)
    root = request.pop("root")
    if re.match(r"^[A-Za-z]:[\\/]", root):
        code, output, truncated = run(["/usr/bin/wslpath", "-a", "-u", root], "/", deadline)
        if code or truncated:
            raise Rejected("path_unavailable")
        root = os.fsdecode(output.rstrip(b"\n"))
    root = Path(root)
    if not root.is_absolute() or not root.is_dir() or root.resolve() != root:
        raise Rejected("path_unavailable")
    if request["action"] == "connection":
        result = {"githubHost": "github.com", "gitInstalled": Path(GIT).is_file(),
                  "ghInstalled": Path(GH).is_file()}
        try:
            result["account"] = gh_login(root, deadline)
        except Rejected as error:
            result["ghStatus"] = str(error)
        return result
    if not Path(GIT).is_file():
        raise Rejected("git_missing")
    return worktree(request, root, deadline)


try:
    print(json.dumps({"result": main()}, ensure_ascii=True))
except Rejected as error:
    print(json.dumps({"error": str(error)}))
except (OSError, ValueError, KeyError, subprocess.SubprocessError):
    print(json.dumps({"error": "git_failed"}))
