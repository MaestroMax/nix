#!/usr/bin/env python3
#VC: usage: compare_writes.py FINISHED_STORE NAME=WORK[:defer] NAME=WORK[:defer] ... [--rounds 12]
#VC: runs reproductions/write_all.cc against several builds in random order; every build is compared with the first one
import argparse, pathlib, random, shutil, statistics, subprocess, tempfile, os

parser = argparse.ArgumentParser()
parser.add_argument("finished")
parser.add_argument("builds", nargs="+")
parser.add_argument("--rounds", type=int, default=12)
arguments = parser.parse_args()
here = pathlib.Path(__file__).resolve().parent
programs = {}
for build in arguments.builds:
    name, work = build.split("=")
    work, _, option = work.partition(":")
    program = pathlib.Path(work) / f"write_all_{name}"
    source = here / "reproductions/write_all.cc"
    if option:
        source = pathlib.Path(work) / "write_all_defer.cc"
        source.write_text("#define DEFER\n" + (here / "reproductions/write_all.cc").read_text())
    subprocess.run([here / "reproductions/build.sh", source, program], check=True, env=os.environ | {"KLAW_WORK": work})
    programs[name] = program
samples = {name: [] for name in programs}
for number in range(arguments.rounds + 1):
    for name in random.sample(sorted(programs), len(programs)):
        directory = tempfile.mkdtemp(dir=pathlib.Path(arguments.finished).parent)
        output = subprocess.run([programs[name], arguments.finished, directory], check=True, text=True, stdout=subprocess.PIPE).stdout
        shutil.rmtree(directory)
        if number:  #VC: the first round only warms up
            samples[name].append(tuple(map(float, output.split()[:2])))
first = next(iter(programs))
for index, label in enumerate(["cpu", "wall"]):
    for name in programs:
        values = [sample[index] for sample in samples[name]]
        differences = [value[index] - other[index] for value, other in zip(samples[name], samples[first])]
        ordered, dropped = sorted(differences), {12: 2, 20: 5}.get(arguments.rounds, 0)
        print(f"{label:4} {name:12} median {statistics.median(values):.3f}s   against {first} {statistics.median(differences):+.3f}s "
              f"[{ordered[dropped]:+.3f}, {ordered[-1 - dropped]:+.3f}]")
