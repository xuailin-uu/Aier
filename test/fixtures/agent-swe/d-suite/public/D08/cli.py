import json
from pathlib import Path
import sys

counts = json.loads(Path(sys.argv[1]).read_text())["counts"]
print(len(counts))
