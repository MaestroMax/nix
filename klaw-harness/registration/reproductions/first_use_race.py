#VC: not a klaw result. Several processes open a store that does not exist yet, at the same moment.
#VC: usage: first_use_race.py <rounds> <processes>
import collections, os, shutil, subprocess, sys, tempfile

nix = os.environ.get("KLAW_WORK", "/home/user/klaw-work") + "/build/src/nix/nix"
environment = dict(os.environ, NIX_CONFIG="substituters =\nbuild-users-group =\n")
results = collections.Counter()
for _ in range(int(sys.argv[1])):
    root = tempfile.mkdtemp(prefix="nixcase.", dir="/dev/shm")
    command = ["nix-store", "--store", "local?root=" + root, "--verify"]
    running = [subprocess.Popen(command, executable=nix, env=environment, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
               for _ in range(int(sys.argv[2]))]
    for process in running:
        messages = process.communicate()[1]
        errors = [line.replace(root, "ROOT") for line in messages.splitlines() if "error" in line]
        results["ok" if process.returncode == 0 else (errors or ["?"])[0]] += 1
    shutil.rmtree(root)
for message, count in results.most_common():
    print(count, message)
