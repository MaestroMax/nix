import fcntl, os, re, signal, subprocess, sys, tempfile, time

work = sys.argv[1]
new, release = sys.argv[2], sys.argv[3]


#VC: private store, state and log directories, so nothing touches the real store
def environment(root):
    paths = {"NIX_STORE_DIR": "store", "NIX_LOCALSTATE_DIR": "var", "NIX_STATE_DIR": "var/nix", "NIX_LOG_DIR": "var/log/nix"}
    return dict(os.environ, NIX_REMOTE="local", HOME=root, **{key: os.path.join(root, value) for key, value in paths.items()})


def tool(binary, name, root):
    link = os.path.join(root, name)
    if not os.path.islink(link):
        os.symlink(os.path.realpath(binary), link)
    return link


def state(process):
    return "still running" if process.poll() is None else f"exited {process.returncode}"


#VC: claim 2: a profile called flake beside a non-empty flake.lock
def endless_loop(name, binary):
    root = tempfile.mkdtemp(dir=work)
    open(os.path.join(root, "flake.lock"), "w").write("{}\n")
    process = subprocess.Popen([tool(binary, "nix-env", root), "-p", os.path.join(root, "flake"), "--delete-generations", "old"],
                               env=environment(root), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(4)
    before = state(process)
    fields = open(f"/proc/{process.pid}/stat").read().rsplit(")", 1)[1].split() if process.poll() is None else None
    seconds = (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK") if fields else 0
    process.send_signal(signal.SIGINT); time.sleep(1.5)
    after_interrupt = state(process)
    process.send_signal(signal.SIGTERM); time.sleep(1.5)
    print(f"[2] {name:8} after 4 s: {before}, {seconds:.1f} s CPU; after SIGINT: {after_interrupt}; after SIGTERM: {state(process)}")
    process.kill(); process.wait()


#VC: claim 8: a stray SIGUSR1 while waiting for a lock that somebody else really holds
def stray_signal(name, binary):
    root = tempfile.mkdtemp(dir=work)
    holder = open(os.path.join(root, "profile.lock"), "w")
    fcntl.flock(holder, fcntl.LOCK_EX)
    process = subprocess.Popen([tool(binary, "nix-env", root), "-p", os.path.join(root, "profile"), "--delete-generations", "old"],
                               env=environment(root), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(2)
    before = state(process)
    process.send_signal(signal.SIGUSR1); time.sleep(1.5)
    print(f"[8] {name:8} waiting for a held lock: {before}; after SIGUSR1, lock still held by us: {state(process)}")
    if process.poll() is None:
        process.kill(); process.wait()


#VC: claim 1: fixed-output and floating content-addressed builds that produce the same store path
def self_deadlock(name, binary, second_name):
    root = tempfile.mkdtemp(dir=work)
    sample = os.path.join(root, "sample"); open(sample, "w").write("hi\n")
    digest = subprocess.check_output([binary, "--extra-experimental-features", "nix-command", "hash", "path", sample], text=True, env=environment(root)).strip()
    expression = f'''let common = {{ system = builtins.currentSystem; builder = "/bin/sh"; outputHashMode = "recursive"; outputHashAlgo = "sha256"; }}; in [
      (derivation (common // {{ name = "same"; outputHash = "{digest}"; args = [ "-c" "/bin/sleep 6; echo hi > $out" ]; }}))
      (derivation (common // {{ name = "{second_name}"; __contentAddressed = true; args = [ "-c" "/bin/sleep 1; echo hi > $out" ]; }})) ]'''
    file = os.path.join(root, "test.nix"); open(file, "w").write(expression)
    log = open(os.path.join(root, "log"), "w")
    start = time.time()
    process = subprocess.Popen([tool(binary, "nix-build", root), file, "--no-out-link", "-j2", "--extra-experimental-features", "ca-derivations",
                                "--option", "sandbox", "false", "--option", "substitute", "false", "--option", "build-users-group", ""],
                               env=environment(root), stdout=log, stderr=log)
    try:
        process.wait(20)
    except subprocess.TimeoutExpired:
        pass
    text = re.sub(r"\x1b\[[0-9;]*m", "", open(log.name).read()).strip().splitlines()
    waiting = open(f"/proc/{process.pid}/wchan").read() if process.poll() is None else "-"
    print(f"[1] {name:8} second name '{second_name}': {state(process)} after {time.time() - start:.0f} s, kernel wait: {waiting}, last line: {text[-1][:90] if text else ''}")
    if process.poll() is None:
        process.kill(); process.wait()


from concurrent.futures import ThreadPoolExecutor
with ThreadPoolExecutor() as pool:
    jobs = []
    for name, binary in (("new", new), ("release", release)):
        jobs += [pool.submit(endless_loop, name, binary), pool.submit(stray_signal, name, binary),
                 pool.submit(self_deadlock, name, binary, "same"), pool.submit(self_deadlock, name, binary, "other")]
    for job in jobs:
        try: job.result()
        except Exception as error: print("script problem:", repr(error))
