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


def run(argv, root, deadline, env=ENV, page_offset=None):
    output = bytearray()
    truncated = False
    position = 0
    digest = hashlib.sha256() if page_offset is not None else None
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
                        result = child.wait(timeout=max(0.01, remaining)), bytes(output), truncated
                        return result if digest is None else (*result, digest.hexdigest(), position)
                    if digest is not None:
                        digest.update(chunk)
                        skip = max(0, page_offset - position)
                        position += len(chunk)
                        chunk = chunk[skip:]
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
        "core.editor", "user.useconfigonly",
    ):
        return True
    return re.fullmatch(r"(remote\..+\.(url|pushurl|fetch|prune|tagopt)|branch\..+\.(remote|merge|rebase|description|pushremote)|alias\.[a-z0-9_-]+)", key) is not None


def update_local_identity(git, config_file, original, name, email):
    # Build both fields together and publish through Git's config lock.
    lock = config_file.with_name("config.lock")
    try:
        descriptor = os.open(lock, os.O_WRONLY | os.O_CREAT | os.O_EXCL, config_file.stat().st_mode & 0o777)
    except FileExistsError:
        raise Rejected("config_changed")
    published = False
    try:
        with os.fdopen(descriptor, "wb") as stream:
            if config_file.read_bytes() != original:
                raise Rejected("config_changed")
            with tempfile.TemporaryDirectory(prefix="toolbox-config-", dir=config_file.parent) as temp:
                draft = Path(temp) / "config"
                draft.write_bytes(original)
                git("config", "--file", str(draft), "--replace-all", "user.name", name)
                git("config", "--file", str(draft), "--replace-all", "user.email", email)
                stream.write(draft.read_bytes())
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(lock, config_file)
        published = True
    finally:
        if not published:
            lock.unlink(missing_ok=True)


def commit_path_allowed(path):
    for part in path.lower().split("/"):
        if part in (".git", ".env", ".ssh", "node_modules", ".venv", "id_rsa", "id_ed25519"):
            return False
        if part.startswith(".env.") and part not in (".env.example", ".env.sample"):
            return False
        if part.endswith((".pem", ".key", ".p12", ".pfx")):
            return False
    return True


def index_state(index, head, branch, config, deadline, copy=False):
    digest = hashlib.sha256(config)
    contents = bytearray()
    if index.exists():
        info = index.stat()
        if not stat.S_ISREG(info.st_mode) or index.is_symlink() or info.st_size > 64 * 1024 * 1024:
            raise Rejected("unsupported_index")
        with index.open("rb") as stream:
            for block in iter(lambda: stream.read(65536), b""):
                if time.monotonic() > deadline:
                    raise Rejected("timeout")
                digest.update(block)
                if copy:
                    contents.extend(block)
    digest.update(json.dumps([head, branch]).encode())
    return digest.hexdigest(), contents


def operation_in_progress(root):
    return any((root / ".git" / name).exists() for name in (
        "MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply", "sequencer",
    ))


def worktree(request, root, deadline):
    action = request["action"]
    existing = metadata(root)
    git_env = dict(ENV, GIT_CEILING_DIRECTORIES=str(root.parent), GIT_LITERAL_PATHSPECS="1")

    def git(*args, permit_failure=False, receive_bytes=False, env=git_env, page_offset=None):
        receipt = run([
            GIT, "-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false",
            "-c", "core.untrackedCache=false", "-c", "gc.auto=0", "-c", "maintenance.auto=false",
            "-c", "commit.gpgSign=false", "-c", "core.attributesFile=/dev/null",
            "-c", "core.excludesFile=/dev/null", "-c", "core.quotePath=false",
            "-c", "core.pager=cat", *args,
        ], root, deadline, env, page_offset)
        result, output, truncated = receipt[:3]
        if result and not permit_failure:
            raise Rejected("git_failed")
        if page_offset is not None:
            import codecs
            version, total = receipt[3:]
            if request.get("version", version) != version or page_offset > total:
                raise Rejected("state_changed")
            decoder = codecs.getincrementaldecoder("utf-8")("replace")
            text = decoder.decode(output, final=not truncated)
            consumed = len(output) - len(decoder.getstate()[0])
            return {"diff": text, "truncated": truncated, "version": version,
                    "nextOffset": page_offset + consumed if truncated else None}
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

    config_file = root / ".git/config"
    if config_file.stat().st_size > LIMIT:
        raise Rejected("output_limit")
    original_config = config_file.read_bytes()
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
    state, index_contents = index_state(index, head, branch, original_config, deadline, action == "commit")
    staged_paths = {part for part in staged.split(b"\0") if part}

    def verify_current_state():
        current_branch = git("symbolic-ref", "--quiet", "HEAD", permit_failure=True)[1]
        current_head = git("rev-parse", "--verify", "HEAD", permit_failure=True)[1] or None
        current_state, _ = index_state(index, current_head, branch, config_file.read_bytes(), deadline)
        if (branch_ref, state) != (current_branch, current_state):
            raise Rejected("state_changed")

    def identity_value(key):
        if key in config:
            return config[key][-1].strip()
        env = dict(git_env)
        env.pop("GIT_CONFIG_GLOBAL")
        status, value, truncated = git("config", "--global", "--no-includes", "--get", key,
                                       permit_failure=True, env=env)
        return value.strip() if status == 0 and not truncated else ""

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
                "identity": {"nameConfigured": bool(identity_value("user.name")),
                             "emailConfigured": bool(identity_value("user.email"))},
                "staged": [os.fsdecode(p) for p in staged.split(b"\0") if p],
                "upstream": git("rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}", permit_failure=True)[1] or None,
                "remotes": remotes, "status": status, "truncated": truncated, "gitFiles": config_files}
    if action == "branches":
        _, output, truncated = git("for-each-ref", "--format=%(refname) %(objectname)", "refs/heads/", "refs/remotes/")
        return {"current": branch, "refs": output.splitlines(), "truncated": truncated}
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
        return git("--no-pager", *args, "--no-ext-diff", "--no-textconv", "--ignore-submodules=all",
                   "--", *paths, *excluded, env=diff_env, page_offset=request.get("offset", 0))
    if action == "remoteRead":
        target = remotes.get(request["remote"], {}).get("github")
        if not target or target.lower() != request["repository"].lower():
            raise Rejected("remote_changed")
        if gh_login(root, deadline).lower() != request["account"].lower():
            raise Rejected("account_changed")
        return remote_read(root, deadline, target, request)
    if state != request["expectedState"]:
        raise Rejected("state_changed")
    if action == "configureIdentity":
        update_local_identity(git, config_file, original_config, request["name"], request["email"])
        return {"kind": "identityConfigured", "scope": "local"}
    if action == "stage":
        # Literal paths only and no directory-wide add. Already staged paths require separate handling.
        paths = request["paths"]
        if set(map(os.fsencode, paths)).intersection(staged_paths):
            raise Rejected("staged_overlap")
        for name in paths:
            target = root / name
            if target.is_symlink() or target.is_dir() or any(
                part.is_symlink() for part in target.parents if part != root and root in part.parents
            ):
                raise Rejected("invalid_path")
        verify_current_state()
        git("add", "--", *paths)
        return {"kind": "staged", "paths": paths}
    if action == "unstage":
        paths = request["paths"]
        if not set(map(os.fsencode, paths)).issubset(staged_paths):
            raise Rejected("other_staged_changes")
        verify_current_state()
        if head:
            git("reset", "--quiet", head, "--", *paths)
        else:
            git("update-index", "--force-remove", "--", *paths)
        return {"kind": "unstaged", "paths": paths}
    if action in ("createBranch", "switchBranch"):
        target = request["branch"]
        exists = git("show-ref", "--verify", "--quiet", "refs/heads/" + target, permit_failure=True)[0] == 0
        create = action == "createBranch"
        if create and not head:
            raise Rejected("branch_unborn")
        if create and exists:
            raise Rejected("branch_exists")
        if not create and not exists:
            raise Rejected("branch_missing")
        verify_current_state()
        if not create or request.get("switch", False):
            if operation_in_progress(root):
                raise Rejected("operation_in_progress")
            option = ["-c"] if create else []
            code, _, _ = git("switch", "--no-guess", "--no-recurse-submodules", *option, target, permit_failure=True)
            if code:
                raise Rejected("switch_conflict")
        else:
            git("branch", "--", target, head)
        return {"kind": "branchCreated" if create else "branchSwitched", "branch": target,
                "current": git("symbolic-ref", "--short", "HEAD", permit_failure=True)[1] or None}
    if action == "commit":
        if not branch or operation_in_progress(root):
            raise Rejected("operation_in_progress")
        global_env = dict(git_env)
        global_env.pop("GIT_CONFIG_GLOBAL")
        local_signing = git("config", "--local", "--no-includes", "--type=bool", "--get",
                            "commit.gpgsign", permit_failure=True)
        global_signing = git("config", "--global", "--no-includes", "--type=bool", "--get",
                             "commit.gpgsign", permit_failure=True, env=global_env)
        if (local_signing[1] or global_signing[1]) == "true":
            raise Rejected("signing_required")
        if not index_contents or not staged_paths:
            raise Rejected("nothing_staged")
        identity = []
        for key in ("user.name", "user.email"):
            value = identity_value(key)
            if not value:
                raise Rejected("identity_required")
            identity += ["-c", key + "=" + value]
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
            selected_paths = set(selected.split(b"\0")) - {b""}
            requested_paths = request.get("paths")
            if selected_paths != staged_paths or (requested_paths is not None
                                                   and set(map(os.fsencode, requested_paths)) != selected_paths):
                raise Rejected("other_staged_changes")
            if not all(commit_path_allowed(os.fsdecode(path)) for path in selected_paths):
                raise Rejected("sensitive_staged")
            verify_current_state()
            tree = git("write-tree", env=commit_env)[1]
            parents = ["-p", head] if head else []
            commit = git(*identity, "commit-tree", tree, *parents, "-m", request["message"])[1]
            if not re.fullmatch(OID, commit):
                raise Rejected("invalid_head")
            git("update-ref", "--no-deref", "-m", "commit: " + request["message"].splitlines()[0],
                "refs/heads/" + branch, commit, head or "0" * len(commit))
        return {"kind": "committed", "branch": branch, "head": commit, "parent": head}
    if action in ("addRemote", "setRemote"):
        name, repo = request["remote"], request["repository"]
        url = f"https://github.com/{repo}.git"
        verify_current_state()
        if action == "addRemote":
            if name in remotes:
                raise Rejected("remote_exists")
            git("remote", "add", name, url)
            return {"kind": "remoteAdded", "remote": name, "repository": repo}
        if name not in remotes:
            raise Rejected("remote_missing")
        if f"remote.{name}.pushurl" in config or len(config[f"remote.{name}.url"]) != 1:
            raise Rejected("push_url_override")
        git("remote", "set-url", name, url)
        return {"kind": "remoteUpdated", "remote": name, "repository": repo}
    if action in ("remoteStatus", "fetch", "pull", "push"):
        return transfer(git, request, root, deadline, remotes, head, branch, verify_current_state)
    raise Rejected("invalid")


def transfer(git, request, root, deadline, remotes, head, branch, verify_current_state):
    action = request["action"]
    name, repo, target_branch = request["remote"], request["repository"], request["branch"]
    writing_target = action == "push" or (action == "remoteStatus" and request.get("usePushTarget"))
    direction = "pushGithub" if writing_target else "github"
    if name not in remotes:
        raise Rejected("remote_missing")
    target = remotes[name][direction]
    if not target or target.lower() != repo.lower():
        raise Rejected("remote_changed")
    if action == "push" and (head != request["head"] or branch != target_branch):
        raise Rejected("remote_changed")
    if action == "pull":
        if not branch or operation_in_progress(root):
            raise Rejected("operation_in_progress")
        if git("status", "--porcelain=v1", "--untracked-files=no")[1]:
            raise Rejected("pull_dirty")
    if gh_login(root, deadline).lower() != request["account"].lower():
        raise Rejected("account_changed")

    # The transport only accepts an explicitly approved GitHub HTTPS target.
    url = f"https://github.com/{repo}.git"
    helper = "credential.https://github.com.helper=!/usr/bin/gh auth git-credential"
    secure = ("-c", "credential.helper=", "-c", helper, "-c", "http.followRedirects=false",
              "-c", "protocol.allow=never", "-c", "protocol.https.allow=always")
    ref = "refs/heads/" + target_branch
    tracking = f"refs/remotes/{name}/{target_branch}"
    receipt = {"repository": repo, "branch": target_branch, "account": request["account"]}

    def remote_head():
        code, output, cut = git(*secure, "ls-remote", "--exit-code", "--", url, ref, permit_failure=True)
        observed, _, observed_ref = output.partition("\t")
        if code == 2:
            return None
        if code or cut or observed_ref != ref or not re.fullmatch(OID, observed):
            raise Rejected("push_unverified" if action == "push" else "fetch_failed")
        return observed

    if action == "remoteStatus":
        return {**receipt, "kind": "remoteStatus", "head": remote_head()}
    verify_current_state()
    if action == "push":
        result, output, _ = git(*secure, "push", "--porcelain", "--no-verify", "--", url, head + ":" + ref,
                                permit_failure=True)
        observed = remote_head()
        if observed != head:
            if "non-fast-forward" in output or "(fetch first)" in output:
                raise Rejected("non_fast_forward")
            raise Rejected("push_unverified" if result == 0 or not observed else "push_rejected")
        receipt.update(kind="pushed", head=head)
        if request.get("setUpstream", False):
            try:
                verify_current_state()
                git("update-ref", tracking, head)
                git("branch", "--set-upstream-to=" + tracking, branch)
            except Rejected:
                receipt["upstreamSet"] = False
            else:
                receipt["upstreamSet"] = True
        return receipt

    code, _, _ = git(*secure, "fetch", "--no-tags", "--no-write-fetch-head", "--no-recurse-submodules",
                     "--refmap=", "--", url, "+" + ref + ":" + tracking, permit_failure=True)
    if code:
        raise Rejected("remote_branch_missing" if remote_head() is None else "fetch_failed")
    fetched = git("rev-parse", "--verify", tracking)[1]
    if not re.fullmatch(OID, fetched):
        raise Rejected("invalid_head")
    receipt.update(kind="fetched", head=fetched, tracking=tracking)
    if action == "fetch":
        return receipt
    verify_current_state()
    if operation_in_progress(root):
        raise Rejected("operation_in_progress")
    if git("status", "--porcelain=v1", "--untracked-files=no")[1]:
        raise Rejected("pull_dirty")
    if head and git("merge-base", "--is-ancestor", fetched, head, permit_failure=True)[0] == 0:
        return {**receipt, "kind": "upToDate", "head": head, "remoteHead": fetched}
    if head and git("merge-base", "--is-ancestor", head, fetched, permit_failure=True)[0] != 0:
        raise Rejected("non_fast_forward")
    code, _, _ = git("merge", "--ff-only", "--no-edit", fetched, permit_failure=True)
    if code or git("rev-parse", "HEAD")[1] != fetched:
        raise Rejected("pull_failed")
    return {**receipt, "kind": "fastForwarded", "localBranch": branch}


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
    remote_action = request["action"] in ("push", "fetch", "pull", "remoteStatus")
    deadline = time.monotonic() + (35 if remote_action else 10)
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


if __name__ == "__main__":
    try:
        print(json.dumps({"result": main()}, ensure_ascii=True))
    except Rejected as error:
        print(json.dumps({"error": str(error)}))
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        print(json.dumps({"error": "git_failed"}))
