import json, os

# A task set that always solves the same 14 of 20 tasks.
SOLVED = set(range(1, 15))

out = []
for i in range(1, 21):
    out.append({"task": f"t{i:02d}", "pass": i in SOLVED})

path = os.environ["TWICE_RESULTS"]
with open(path, "w") as fh:
    for row in out:
        fh.write(json.dumps(row) + "\n")
