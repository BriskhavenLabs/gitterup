"""Measure local manager startup and project overview reads with fictional data.

Run from the repository root after building the release binary. This starts
an isolated loopback manager. It does not enroll a worker or schedule jobs.
"""
import json
import os
import pathlib
import sqlite3
import statistics
import subprocess
import tempfile
import time
import urllib.request


def _records(names):
    for index, project in enumerate(names):
        for number in range(100):
            name = f"test-{index}-{number}"
            result = "failure" if number == 99 and index % 10 == 0 else "success"
            body = dict(
                name=name,
                project=project,
                scenario="project",
                stage="finished",
                started=number,
                finished=number + 1,
                sha="sample",
                result=result,
                cleanup="clean",
            )
            yield name, project, json.dumps(body)


def _measure(root, names, manager, start):
    while not (root / "service.ready").exists():
        if manager.poll() is not None or time.monotonic() - start > 240:
            raise RuntimeError("The trial manager did not start")
        time.sleep(0.1)
    print(f"Startup {time.monotonic() - start:.2f}s")
    url, session = (root / "dashboard.url").read_text().strip().split("#")
    db = sqlite3.connect(root / "jobs.sqlite")
    try:
        with db:
            db.executemany("INSERT INTO jobs VALUES (?,?,?)", _records(names))
    finally:
        db.close()

    client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    times = []
    for project in names[:25]:
        request = urllib.request.Request(
            url + "api/status?project=" + project, headers={"x-gitterup": session}
        )
        start = time.monotonic()
        with client.open(request, timeout=10) as response:
            data = response.read()
        times.append((time.monotonic() - start) * 1000)
        state = json.loads(data)
        assert [item["name"] for item in state["overview"]] == names
        assert sum(item["last"]["result"] == "failed" for item in state["overview"]) == 50
        assert len(state["jobs"]) == 50
        assert all(job["project"] == project for job in state["jobs"])
    def alerts(*args):
        return subprocess.run(
            ["target/release/gitterup", "--data", str(root), *args, "alerts", "--check"],
            capture_output=True, text=True, timeout=10
        )

    all_projects = alerts()
    assert all_projects.returncode == 3, all_projects.stderr
    assert all_projects.stdout.splitlines() == [
        f"{name} · Last project test failed" for name in names[::10]
    ]
    selected = alerts("--selected", names[10])
    assert selected.returncode == 3
    assert selected.stdout.strip() == f"{names[10]} · Last project test failed"
    clean = alerts("--selected", names[1])
    assert clean.returncode == 0 and clean.stdout.strip() == "No projects need attention."
    assert alerts("--selected", "example/unconnected").returncode == 1
    print(
        f"500 projects, 50,000 jobs, 25 reads. Median {statistics.median(times):.1f} ms, "
        f"max {max(times):.1f} ms, last response {len(data) // 1024} KiB"
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="gu-overview-") as folder:
        projects = [f"sample-{n // 25:02}/project-{n:04}" for n in range(500)]
        launched = time.monotonic()
        process = subprocess.Popen(
            ["target/release/gitterup", "--data", folder, "serve", "--port", "0", "--desktop"],
            env={"GITTERUP_PROJECT": ",".join(projects), "GH_TOKEN": "unused", "PATH": os.defpath},
            stdout=subprocess.DEVNULL,
        )
        try:
            _measure(pathlib.Path(folder), projects, process, launched)
        finally:
            process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
