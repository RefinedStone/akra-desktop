# G8 비교 스크립트

```python
"""Compare Plan 27 G8 Git primitives in a disposable repository."""

import os
import subprocess
import tempfile
from pathlib import Path
from statistics import median
from time import perf_counter


def compare(repo):
    git_env = {
        key: value for key, value in os.environ.items() if not key.startswith("GIT_")
    }
    git_env.update(
        GIT_CONFIG_NOSYSTEM="1",
        GIT_CONFIG_GLOBAL=os.devnull,
        GIT_TEMPLATE_DIR=str(repo / "empty-template"),
        GIT_AUTHOR_DATE="2026-12-11T00:00:00Z",
        GIT_COMMITTER_DATE="2026-12-11T00:00:00Z",
    )
    Path(git_env["GIT_TEMPLATE_DIR"]).mkdir()

    def command(*args, data=None, env=None):
        return subprocess.run(
            ["git", *args], cwd=repo, input=data, capture_output=True,
            env={**git_env, **(env or {})},
        )

    def git(*args, data=None, env=None):
        result = command(*args, data=data, env=env)
        result.check_returncode()
        return result.stdout.decode("utf-8").strip()

    def commit(name, path, content):
        (repo / path).write_text(content + "\n", encoding="utf-8")
        git("add", path)
        git("commit", "-qm", name)
        return git("rev-parse", "HEAD")

    def memory_merge(parent, ours, pick):
        return command(
            "merge-tree", "--write-tree", "--name-only", "--no-messages", "-z",
            f"--merge-base={parent}", ours, pick,
        )

    def preview(start, picks):
        tree = git("rev-parse", start + "^{tree}")
        selected = set(picks)
        order = git("rev-list", "--topo-order", "--reverse", *picks, "--")
        predictions = {}
        clean_trees = []
        for pick in (oid for oid in order.splitlines() if oid in selected):
            parent = git("rev-parse", pick + "^")
            if f"+ {pick}" not in git("cherry", start, pick, parent).splitlines():
                predictions[pick] = "already applied"
                continue
            if tree is None:
                predictions[pick] = "after conflict"
                continue
            ours = git("commit-tree", tree, "-m", "Akra cherry-pick preview")
            result = memory_merge(parent, ours, pick)
            if result.returncode == 1:
                predictions[pick] = "conflict"
                tree = None
                continue
            result.check_returncode()
            new_tree = result.stdout.split(b"\0")[0].decode()
            predictions[pick] = "already applied" if new_tree == tree else "clean"
            if new_tree != tree:
                clean_trees.append((pick, new_tree))
            tree = new_tree
        return predictions, tree, clean_trees

    def apply_git(picks):
        for pick in picks:
            git("-c", "rerere.enabled=false", "cherry-pick", "--no-edit", "--no-gpg-sign", pick)

    def create_commit(pick, tree, head):
        author, email, date, message = git(
            "show", "-s", "--format=%an%x00%ae%x00%aI%x00%B", pick,
        ).split("\0", 3)
        return git(
            "commit-tree", tree, "-p", head, "-F", "-",
            data=(message + "\n").encode(),
            env={"GIT_AUTHOR_NAME": author, "GIT_AUTHOR_EMAIL": email, "GIT_AUTHOR_DATE": date},
        )

    def build_objects(start, picks):
        head = start
        for pick in picks:
            parent = git("rev-parse", pick + "^")
            result = memory_merge(parent, head, pick)
            if result.returncode == 1:
                return None, result.stdout.split(b"\0")[1].decode()
            result.check_returncode()
            tree = result.stdout.split(b"\0")[0].decode()
            head = create_commit(pick, tree, head)
        return head, None

    def publish(ref, tip, expected):
        return command("update-ref", ref, tip, expected)

    git("init", "-q", "-b", "target")
    git("config", "user.name", "G8 fixture")
    git("config", "user.email", "g8@example.invalid")
    git("config", "core.autocrlf", "false")
    git("config", "gc.auto", "0")
    ancestor = commit("common base", "shared", "base")
    start = commit("target-only", "shared", "target")
    git("switch", "-qc", "topic", ancestor)
    clean = [commit(f"clean-{n}", f"file-{n}", str(n)) for n in range(12)]
    git("commit", "-q", "--allow-empty", "-m", "source was empty")
    empty = git("rev-parse", "HEAD")
    conflict = commit("conflict", "shared", "topic")
    later = commit("later", "later", "later")
    git("switch", "-q", "target")

    predicted, expected_tree, clean_trees = preview(start, clean)
    assert list(predicted) == clean and set(predicted.values()) == {"clean"}
    assert git("rev-parse", "HEAD") == start and not git("status", "--porcelain")
    apply_git(clean)
    applied = git("rev-parse", "HEAD")
    assert git("rev-parse", "HEAD^{tree}") == expected_tree
    object_tip, error = build_objects(start, clean)
    assert not error and object_tip == applied
    assert git("log", "--reverse", "--format=%s", f"{start}..{object_tip}").splitlines() == [
        f"clean-{n}" for n in range(12)
    ]
    print(f"clean: same tip {applied}, same tree {expected_tree}, same 12 subjects in order")

    git("reset", "--keep", start)
    apply_git([clean[0]])
    checkpoint = git("rev-parse", "HEAD")
    predicted, _, _ = preview(checkpoint, [clean[0], clean[0], empty])
    assert predicted == {clean[0]: "already applied", empty: "already applied"}
    for skipped in (clean[0], empty):
        assert command("cherry-pick", "--no-edit", "--no-gpg-sign", skipped).returncode != 0
        git("cherry-pick", "--abort")
        assert git("rev-parse", "HEAD") == checkpoint
    print("duplicate and originally empty: current preview skips both, bare Git stops on both")

    git("reset", "--keep", start)
    conflict_picks = [clean[0], conflict, later]
    assert list(preview(start, conflict_picks)[0].values()) == ["clean", "conflict", "after conflict"]
    assert build_objects(start, conflict_picks) == (None, "shared")
    assert git("rev-parse", "HEAD") == start and not git("status", "--porcelain")
    apply_git([clean[0]])
    assert command("cherry-pick", "--no-edit", "--no-gpg-sign", conflict).returncode != 0
    assert git("rev-parse", "CHERRY_PICK_HEAD") == conflict
    assert git("rev-parse", "HEAD") == checkpoint and git("diff", "--name-only", "--diff-filter=U") == "shared"
    assert not (repo / "later").exists()
    git("cherry-pick", "--abort")
    git("reset", "--keep", start)
    assert git("rev-parse", "HEAD") == start and not git("status", "--porcelain")
    print("conflict: both stop before later pick; standard path pauses with a marker and abort restores group base")

    target = "refs/heads/target"
    git("update-ref", "refs/heads/detached-candidate", start)
    assert publish("refs/heads/detached-candidate", object_tip, start).returncode == 0
    assert publish("refs/heads/detached-candidate", checkpoint, start).returncode != 0
    assert git("rev-parse", "detached-candidate") == object_tip
    assert publish(target, object_tip, start).returncode == 0
    assert git("rev-parse", "HEAD") == object_tip and git("diff", "--cached", "--name-only")
    git("reset", "--hard", start)
    print("ref guard: stale expected SHA refused; updating the checked-out ref alone leaves its index behind")

    def standard_apply():
        apply_git(clean)

    def objects_and_ref():
        candidate, error = build_objects(start, clean)
        assert not error and candidate == object_tip
        publish("refs/heads/detached-candidate", candidate, start).check_returncode()

    def reuse_trees_and_ref():
        head = start
        for pick, tree in clean_trees:
            head = create_commit(pick, tree, head)
        assert head == object_tip
        publish("refs/heads/detached-candidate", head, start).check_returncode()

    runs = [
        ("preview", lambda: preview(start, clean)),
        ("standard_apply", standard_apply),
        ("objects_and_ref", objects_and_ref),
        ("reuse_trees_and_ref", reuse_trees_and_ref),
    ]
    timings = {name: [] for name, _ in runs}
    for iteration in range(7):
        sequence = runs if iteration % 2 == 0 else list(reversed(runs))
        for name, run in sequence:
            git("reset", "--keep", start)
            git("update-ref", "refs/heads/detached-candidate", start)
            started = perf_counter()
            run()
            timings[name].append(1000 * (perf_counter() - started))
    for name, values in timings.items():
        values_ms = ", ".join(f"{n:.1f}" for n in values)
        print(f"{name}: {median(values):.1f} ms median [{values_ms}]")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="akra-cherry-pick-g8-") as directory:
        compare(Path(directory))
```
