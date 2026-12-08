import subprocess
from pathlib import Path

root = Path(r"C:\projects\ai-pm\ai-frontend")
lint_files = set(
    line.strip()
    for line in Path(r"C:\Users\ADMINI~1\AppData\Local\Temp\lint_files.txt").read_text().splitlines()
    if line.strip()
)
changed = subprocess.run(
    ["git", "diff", "--name-only"], cwd=root, capture_output=True, text=True
).stdout.splitlines()
changed_win = set(
    "C:\\projects\\ai-pm\\ai-frontend\\" + c.replace("/", "\\") for c in changed
)
overlap = sorted(changed_win & lint_files)
print("changed files with lint errors:", overlap)
print("total changed:", len(changed_win), "lint-error files:", len(lint_files))
