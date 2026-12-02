import json
from pathlib import Path
import subprocess
import tempfile
import unittest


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
