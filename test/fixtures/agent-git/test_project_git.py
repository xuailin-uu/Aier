import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch


WORKER = Path(__file__).resolve().parents[3] / "src-tauri/src/modules/ai/project_git.py"


class ProjectGitTests(unittest.TestCase):
    def setUp(self):
        fixture = tempfile.TemporaryDirectory()
        self.addCleanup(fixture.cleanup)
        self.project = Path(fixture.name) / "project"
        self.project.mkdir()

    def call(self, action, **arguments):
        request = json.dumps({"root": str(self.project), "action": action, **arguments}) + "\n"
        with subprocess.Popen(["/usr/bin/python3", "-I", str(WORKER)], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True) as worker:
            try:
                worker.stdin.write(request)
                worker.stdin.flush()
                result = json.loads(worker.stdout.readline())
                self.assertEqual(worker.wait(timeout=15), 0)
                return result
            finally:
                if worker.poll() is None:
                    worker.kill()

    def git(self, *arguments):
        return subprocess.check_output(["/usr/bin/git", "-C", str(self.project), *arguments], text=True).strip()

    def initialize(self):
        self.assertEqual(self.call("init", branch="develop")["result"]["branch"], "develop")
        self.git("config", "--local", "user.name", "Fixture")
        self.git("config", "--local", "user.email", "fixture@example.invalid")

    def status(self):
        return self.call("status")["result"]

    def test_directory_markers_and_local_commit(self):
        (self.project / ".gitignore").write_text("local\n")
        self.assertEqual(self.status(), {"kind": "directory", "gitFiles": [".gitignore"]})
        self.initialize()
        (self.project / "feature.txt").write_text("first\n")
        state = self.status()
        self.assertIsNone(state["head"])
        self.assertIn("?? feature.txt", state["status"])
        self.assertEqual(self.call("stage", paths=["feature.txt"], expectedState=state["state"])["result"]["paths"],
                         ["feature.txt"])
        self.assertIn("+first", self.call("diff", staged=True)["result"]["diff"])
        receipt = self.call("commit", paths=["feature.txt"], message="add feature",
                            expectedState=self.status()["state"])["result"]
        self.assertEqual(receipt["head"], self.git("rev-parse", "HEAD"))
        self.assertIn("add feature", self.call("log", limit=3, paths=["feature.txt"])["result"]["history"])
        self.assertIn("+first", self.call("show", head=receipt["head"])["result"]["diff"])
        self.assertEqual(self.status()["staged"], [])
        self.assertTrue((self.project / ".gitignore").is_file())

    def test_existing_staged_content_and_stale_state(self):
        self.initialize()
        (self.project / "existing.txt").write_text("existing\n")
        (self.project / "candidate.txt").write_text("candidate\n")
        before = self.status()["state"]
        self.git("add", "existing.txt")
        self.assertEqual(self.call("stage", paths=["candidate.txt"], expectedState=before), {"error": "state_changed"})
        staged = self.status()
        self.assertEqual(self.call("commit", paths=["candidate.txt"], message="candidate",
                                   expectedState=staged["state"]), {"error": "other_staged_changes"})
        self.assertEqual(self.call("stage", paths=["existing.txt"], expectedState=staged["state"]),
                         {"error": "staged_overlap"})
        self.assertEqual(self.status()["staged"], ["existing.txt"])

    def test_repository_remote_targets_and_no_raw_url(self):
        self.initialize()
        self.call("addRemote", remote="origin", repository="octocat/Spoon-Knife", expectedState=self.status()["state"])
        self.git("config", "remote.origin.pushurl", "git@github.com:octocat/Hello-World.git")
        self.git("remote", "add", "private", "https://fake-token@github.com/octocat/private")
        remotes = self.status()["remotes"]
        self.assertEqual(remotes["origin"], {"github": "octocat/Spoon-Knife", "pushGithub": "octocat/Hello-World"})
        self.assertIsNone(remotes["private"]["github"])
        self.assertNotIn("fake-token", json.dumps(remotes))
        self.assertEqual(self.call("remoteRead", remote="origin", repository="octocat/another", account="octocat",
                                   resource="pullRequests"), {"error": "remote_changed"})

    def test_missing_identity_recovers_in_place_without_disturbing_the_index(self):
        self.initialize()
        self.git("config", "--local", "user.name", "")
        self.git("config", "--local", "user.email", "")
        (self.project / "feature.txt").write_text("hello\n")
        (self.project / ".env").write_text("FIXTURE=1\n")
        self.git("add", "feature.txt")
        before = self.status()
        self.assertEqual(before["identity"], {"nameConfigured": False, "emailConfigured": False})
        self.assertEqual(self.call("commit", message="first", expectedState=before["state"]),
                         {"error": "identity_required"})

        lock = self.project / ".git/config.lock"
        lock.write_text("another writer")
        arguments = {"name": "测试者", "email": "fixture@example.invalid", "expectedState": before["state"]}
        self.assertEqual(self.call("configureIdentity", **arguments), {"error": "config_changed"})
        self.assertEqual(lock.read_text(), "another writer")
        lock.unlink()

        configured = self.call("configureIdentity", **arguments)
        self.assertEqual(configured["result"], {"kind": "identityConfigured", "scope": "local"})
        ready = self.status()
        self.assertNotEqual(ready["state"], before["state"])
        self.assertEqual(ready["staged"], ["feature.txt"])
        self.assertEqual(self.call("commit", message="first", expectedState=before["state"]),
                         {"error": "state_changed"})
        committed = self.call("commit", message="first", expectedState=ready["state"])
        self.assertEqual(committed["result"]["head"], self.git("rev-parse", "HEAD"))
        self.assertEqual(self.git("log", "-1", "--format=%an <%ae>"), "测试者 <fixture@example.invalid>")
        self.assertIn("?? .env", self.status()["status"])
        self.assertEqual(self.call("commit", message="empty", expectedState=self.status()["state"]),
                         {"error": "nothing_staged"})

    def test_unstage_preserves_file_before_and_after_the_first_commit(self):
        self.initialize()
        file = self.project / "tracked file.txt"
        file.write_text("first\n")
        self.git("add", "tracked file.txt")
        unstage = lambda: self.call("unstage", paths=["tracked file.txt"], expectedState=self.status()["state"])
        self.assertEqual(unstage()["result"]["kind"], "unstaged")
        self.assertIn('?? "tracked file.txt"', self.status()["status"])
        self.git("add", "tracked file.txt")
        self.git("commit", "-m", "first")
        file.write_text("second\n")
        self.git("add", "tracked file.txt")
        self.assertEqual(unstage()["result"]["kind"], "unstaged")
        self.assertEqual(file.read_text(), "second\n")
        self.assertIn(' M "tracked file.txt"', self.status()["status"])

    def test_commit_reviewed_staged_set_over_old_path_limit(self):
        self.initialize()
        for i in range(40):
            (self.project / f"file{i}.txt").write_text(str(i))
        self.git("add", "--", *[f"file{i}.txt" for i in range(40)])
        (self.project / ".env").write_text("FIXTURE=1\n")
        self.git("add", ".env")
        self.assertEqual(self.call("commit", message="bulk", expectedState=self.status()["state"]),
                         {"error": "sensitive_staged"})
        self.call("unstage", paths=[".env"], expectedState=self.status()["state"])
        self.assertEqual(self.call("commit", message="bulk", expectedState=self.status()["state"])["result"]["kind"],
                         "committed")
        self.assertEqual(len(self.git("ls-files").splitlines()), 40)

    def test_branch_switch_protects_dirty_worktree_and_existing_branches(self):
        self.initialize()
        file = self.project / "sample.txt"
        file.write_text("original\n")
        self.git("add", "sample.txt")
        self.git("commit", "-m", "initial")
        create = self.call("createBranch", branch="feature/sample", switch=True, expectedState=self.status()["state"])
        self.assertEqual(create["result"]["current"], "feature/sample")
        file.write_text("branch\n")
        self.git("commit", "-am", "branch change")
        self.assertEqual(self.call("createBranch", branch="feature/sample", expectedState=self.status()["state"]),
                         {"error": "branch_exists"})
        self.assertEqual(self.call("branches")["result"]["current"], "feature/sample")
        file.write_text("uncommitted\n")
        result = self.call("switchBranch", branch="develop", expectedState=self.status()["state"])
        self.assertEqual(result, {"error": "switch_conflict"})
        self.assertEqual(file.read_text(), "uncommitted\n")
        self.assertEqual(self.status()["branch"], "feature/sample")
        self.git("commit", "-am", "preserve work")
        self.assertEqual(self.call("switchBranch", branch="develop", expectedState=self.status()["state"])
                         ["result"]["current"], "develop")

    def test_local_pull_push_and_readback_against_an_isolated_remote(self):
        self.initialize()
        (self.project / "README").write_text("initial\n")
        self.git("add", "README")
        self.git("commit", "-m", "initial")
        remote = self.project.parent / "remote.git"
        peer = self.project.parent / "peer"
        subprocess.run(["/usr/bin/git", "init", "--quiet", "--bare", "--initial-branch=develop", str(remote)], check=True)
        sys.dont_write_bytecode = True
        spec = importlib.util.spec_from_file_location("project_git_worker", WORKER)
        worker = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(worker)
        url = "https://github.com/fixture/project.git"
        calls = []
        lose_readback = False
        fake_gh = self.project.parent / "gh"
        fake_gh.touch()

        def fixture_run(argv, root, _deadline, env=worker.ENV):
            nonlocal lose_readback
            if argv[0] == worker.GH:
                self.assertEqual(argv[1:], ["api", "--hostname", "github.com", "user", "--jq", ".login"])
                return 0, b"fixture\n", False
            if url in argv and any(command in argv for command in ("push", "fetch", "ls-remote")):
                self.assertIn("protocol.allow=never", argv)
                self.assertIn("protocol.https.allow=always", argv)
                calls.append(argv)
                if lose_readback and "ls-remote" in argv:
                    lose_readback = False
                    return 128, b"", False
                argv = [str(remote) if value == url else
                        "protocol.file.allow=always" if value == "protocol.https.allow=always" else value
                        for value in argv]
            result = subprocess.run(argv, cwd=root, env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=12)
            return result.returncode, result.stdout[:worker.LIMIT], len(result.stdout) > worker.LIMIT

        def operation(action, **kwargs):
            return worker.worktree({"action": action, **kwargs}, self.project, time.monotonic() + 15)

        def transport(action, **kwargs):
            return operation(action, expectedState=operation("status")["state"], remote="origin",
                             repository="fixture/project", branch="develop", account="fixture", **kwargs)

        with patch.object(worker, "run", fixture_run), patch.object(worker, "GH", str(fake_gh)):
            def set_remote(action, repo):
                return operation(action, expectedState=operation("status")["state"], remote="origin", repository=repo)
            set_remote("addRemote", "fixture/previous")
            set_remote("setRemote", "fixture/project")
            self.assertIsNone(transport("remoteStatus")["head"])
            first = self.git("rev-parse", "HEAD")
            receipt = transport("push", head=first, setUpstream=True)
            self.assertEqual(receipt["head"], first)
            self.assertTrue(receipt["upstreamSet"])
            self.assertEqual(self.git("rev-parse", "--abbrev-ref", "@{upstream}"), "origin/develop")
            self.assertEqual(transport("remoteStatus", usePushTarget=True)["head"], first)

            (self.project / "README").write_text("GitHub received the update\n")
            self.git("commit", "-am", "test push readback")
            first = self.git("rev-parse", "HEAD")
            push_count = sum("push" in command for command in calls)
            lose_readback = True
            with self.assertRaisesRegex(worker.Rejected, "push_unverified"):
                transport("push", head=first)
            self.assertEqual(transport("remoteStatus", usePushTarget=True)["head"], first)
            self.assertEqual(sum("push" in command for command in calls), push_count + 1)

            subprocess.run(["/usr/bin/git", "clone", "--quiet", str(remote), str(peer)], check=True)
            (peer / "remote.txt").write_text("peer change\n")
            def peer_git(*arguments):
                return subprocess.check_output(["/usr/bin/git", "-C", str(peer), "-c", "user.name=Peer",
                                                "-c", "user.email=peer@example.invalid", *arguments], text=True).strip()
            peer_git("add", "remote.txt")
            peer_git("commit", "-m", "peer update")
            peer_git("push", "--quiet")
            remote_head = peer_git("rev-parse", "HEAD")
            self.assertEqual(transport("fetch")["head"], remote_head)
            self.assertEqual(self.git("rev-parse", "HEAD"), first)
            self.assertEqual(transport("pull")["kind"], "fastForwarded")
            self.assertEqual(self.git("rev-parse", "HEAD"), remote_head)
            self.assertEqual((self.project / "remote.txt").read_text(), "peer change\n")
            self.assertEqual(transport("pull")["kind"], "upToDate")

            (peer / "remote.txt").write_text("another peer change\n")
            peer_git("commit", "-am", "peer moves ahead")
            peer_git("push", "--quiet")
            (self.project / "README").write_text("local change\n")
            with self.assertRaisesRegex(worker.Rejected, "pull_dirty"):
                transport("pull")
            self.git("commit", "-am", "local moves ahead")
            local = self.git("rev-parse", "HEAD")
            with self.assertRaisesRegex(worker.Rejected, "non_fast_forward"):
                transport("pull")
            with self.assertRaisesRegex(worker.Rejected, "non_fast_forward"):
                transport("push", head=local)
            self.assertEqual(self.git("rev-parse", "HEAD"), local)
            self.assertEqual(transport("remoteStatus")["head"], peer_git("rev-parse", "HEAD"))
            self.assertTrue(calls)

    def test_linked_git_metadata_stops_before_git(self):
        (self.project / ".git").write_text("gitdir: ../external\n")
        self.assertEqual(self.call("status"), {"error": "external_metadata"})

    def test_excludes_credential_files_and_refuses_executable_config(self):
        self.initialize()
        (self.project / ".env").write_text("TEST_TOKEN=fixture\n")
        self.git("add", "-f", ".env")
        self.assertEqual(self.call("diff", staged=True)["result"]["diff"], "")
        self.git("config", "filter.external.clean", "false")
        self.assertEqual(self.call("status"), {"error": "unsupported_config"})


if __name__ == "__main__":
    unittest.main()
