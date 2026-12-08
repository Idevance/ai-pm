import re
from collections import Counter

log = open(r"C:\Users\Administrator\AppData\Local\Temp\aipm_full_test4.log",
           encoding="utf-8", errors="replace").read()
suite = None
c = Counter()
for line in log.splitlines():
    m = re.search(r"Running tests..([a-z_0-9]+)\.rs", line)
    if m:
        suite = m.group(1)
    if "test result: FAILED" in line and suite:
        f = int(re.search(r"(\d+) failed", line).group(1))
        c[suite] += f
for k, v in c.most_common(25):
    print(v, k)
print("total failed suites:", len(c), "sum:", sum(c.values()))
