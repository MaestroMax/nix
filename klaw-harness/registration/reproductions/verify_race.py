#VC: not a klaw result. One process adds paths while another runs `nix-store --verify`. Does verify unregister a path whose files exist?
#VC: usage: verify_race.py <unrelated store entries> <seconds>
import glob, os, shutil, sqlite3, subprocess, sys, tempfile, time

nix = os.environ.get("KLAW_WORK", "/home/user/klaw-work") + "/build/src/nix/nix"
environment = dict(os.environ, NIX_CONFIG="substituters =\nbuild-users-group =\nexperimental-features = nix-command\n")
root = tempfile.mkdtemp(prefix="nixcase.", dir="/dev/shm")
store = "local?root=" + root

#VC: run one nix command under the name of the old command line tools
def nix_command(name, *arguments):
    return subprocess.Popen([name, *arguments], executable=nix, env=environment, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

try:
    nix_command("nix-store", "--store", store, "--verify").communicate()
    #VC: unrelated files make the directory listing take longer, as in a large store
    for number in range(int(sys.argv[1])):
        open(f"{root}/nix/store/{number:032d}-filler", "w").close()
    expression = 'map (n: builtins.toFile "added-${toString n}" "${toString builtins.currentTime} ${toString n}") (builtins.genList (n: n) 20000)'
    adder = nix_command("nix", "eval", "--store", store, "--impure", "--json", "--expr", expression)
    lost, rounds, deadline = set(), 0, time.time() + float(sys.argv[2])
    while adder.poll() is None and time.time() < deadline:
        _, messages = nix_command("nix-store", "--store", store, "--verify").communicate()
        rounds += 1
        lost |= {line.split("'")[1] for line in messages.splitlines() if "disappeared, removing" in line}
    adder.kill()
    adder.wait()
    database = sqlite3.connect(root + "/nix/var/nix/db/db.sqlite")
    valid = {row[0] for row in database.execute("select path from ValidPaths")}
    present = {"/nix/store/" + os.path.basename(path) for path in glob.glob(root + "/nix/store/*-added-*")}
    print(f"verify runs: {rounds}, paths added: {len(present)}")
    print(f"removed from the database by verify although the file exists: {len((lost & present) - valid)}")
finally:
    shutil.rmtree(root)
