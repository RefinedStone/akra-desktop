# Diagnose an occupied legacy planning namespace

Run this command from the Git checkout you want to inspect:

```text
akra planning-recovery diagnose [workspace_dir]
```

Set `AKRA_HOME` to the absolute path of the profile used by the old release if it
is not the current profile. For an unsupported linked-worktree layout, run the
command from the primary checkout.

`legacy_namespace: occupied` means an entry exists at the historical v1.3.5
project path. It does not mean that the entry contains a database, or that it
belongs to this checkout. A different Git repository can reuse the same path.
Keep the historical directory unchanged. The command does not authorize
recovery or import.

`legacy_namespace: overlaps_current_namespace` means the current incarnation
marker names the same path. This is still a path observation, not a report about
the database or its owner. `legacy_namespace: absent` means no historical entry
was found for this checkout in the selected profile. Check the old profile
before concluding that the data is missing.

The command reads Git metadata, an existing incarnation marker if needed, and
directory metadata. It does not initialize configuration, create a marker, or
open, copy, select, or modify a planning database. A successful exit means the
inspection completed, not that a database is safe to use.

## Import the v1.3.5 planning data (#2588)

v1.3.5 kept planning tasks in a project path that has no repository marker. The
current version cannot prove from the path alone that this data belongs to the
checkout, so it starts in its own path and the old tasks do not show. Import them
explicitly when you know the data is yours:

```text
akra planning-recovery import --source <path printed by diagnose> [workspace_dir]
```

Before you run it, stop the Akra Gateway, Desktop and TUI for this repository, and
stop the old v1.3.5 version. The command takes the repository kernel lock. If a
kernel holds the lock, the command stops and changes nothing.

The command does these steps:

1. It runs the same inspection as `diagnose`. `--source` must name the printed path.
2. It reads a consistent SQLite snapshot of the old database into a new private file
   next to the current database. It never writes the old database.
3. It opens the copy with the normal checks. The copy must be the published schema 5
   (or a supported newer schema), and it must name this checkout as its repository.
   Then the normal migration runs on the copy.
4. It publishes the copy as the current database without overwriting a file.

What it does with the current database:

| Current database | Result |
| --- | --- |
| Absent | The copy becomes the current database. |
| Exists with no planning task (a new version opened the repository once) | The command moves it to `planning-authority.db.before-legacy-import-<unix time>` in the same folder and keeps it. Then the copy becomes the current database. |
| Exists with one or more planning tasks | The command stops. It does not merge or overwrite. Both databases stay unchanged. |
| Already holds this import | The command prints `legacy_import: already_imported` and changes nothing. |

If a step fails, the command removes its own copy and keeps both databases
unchanged. Fix the cause in the error message and run the command again.

Rollback: the old database is not changed, so v1.3.5 keeps working with it. Changes
that you make with the new version are not written back to the old database. The old
version cannot open the migrated copy (schema 21 is newer than it supports).

Limits: tasks that the old version writes after the snapshot are not imported. The
command imports the planning database only.
