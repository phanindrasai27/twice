import json, os, random

# A task set that really solves about 60% of tasks, with run-to-run noise.
# The seed comes from TWICE_RUN so each rerun draws a different sample.
seed = int(os.environ.get("TWICE_RUN", "0"))
rng = random.Random(seed)

out = []
for i in range(1, 21):
    out.append({"task": f"t{i:02d}", "pass": rng.random() < 0.60})

path = os.environ["TWICE_RESULTS"]
with open(path, "w") as fh:
    for row in out:
        fh.write(json.dumps(row) + "\n")
