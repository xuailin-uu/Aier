"""Create the deterministic, content-free corpus in the isolated benchmark directory."""
from pathlib import Path
import sys

root = Path(sys.argv[1]).resolve()
if not root.is_relative_to(Path(r"D:\DeveloperToolbox")) or root.name != "corpus":
    raise ValueError("Expected an isolated corpus under the build root")
for project in range(500):
    folder = root / f"project-{project:04}"
    folder.mkdir(exist_ok=True, parents=True)
    for i in range(200):
        if i == 0:
            name = "package.json"
        elif i % 5 == 0:
            name = f"年度报告-{project:04}-{i:03}.pdf"
        elif i % 5 == 1:
            name = f"widget-{i:03}.tsx"
        elif i % 5 == 2:
            name = f"readme-{project:04}-{i:03}.md"
        else:
            name = f"module-{project:04}-{i:03}.rs"
        path = folder / name
        if not path.exists():
            path.touch(exist_ok=False)
print("corpus ready")
