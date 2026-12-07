# SQLite transaction replay

This checks read-your-writes and persistence using the database crate, its production Tokio runtime, and SQLite. Search requests are outside these cases. The fixture supplies the project's built-in search stub.

The fixture registers two secondary indexes on an empty table, then exercises both alongside the built-in ID and creation-time indexes. It reads complete documents through all four indexes in ascending and descending order before and after real commits. It also covers changes to indexed fields, replacements that keep both indexed keys, pending and committed deletions, and a rolled-back deletion.

Run the same replay against the base and candidate commits from a checkout with both commits available. The driver stages the normal Rust dependency closure of the database and SQLite crates from the selected revision into a fresh temporary directory. It uses the shared workspace helper in the parent directory, adds the replay as a workspace member, checks every resolved external package against the revision's lockfile, then runs Cargo with the resulting lockfile. The SQLite database lives in a separate temporary directory. Setting an absolute Cargo target directory allows both runs to share dependencies.

```sh
export CARGO_TARGET_DIR="$PWD/target/transaction-index-replay"
python3 replay.py /path/to/convex-backend c55b6c25c8e4b671b0d6e4feb7523603347df554
python3 replay.py /path/to/convex-backend c8773666e88a1d8d13ea1601ae273d5d95efb001
```

Use the Rust nightly pinned by the source checkout. Building the native dependencies requires a C/C++ toolchain, CMake, libclang, OpenSSL, and the Protocol Buffers compiler with its include files. With CMake 4, older vendored build scripts may require `CMAKE_POLICY_VERSION_MINIMUM=3.5`. Cargo can fetch missing locked dependencies. The driver uses Python 3.11 or newer, Git, and tar. Run the commands above from this directory with the parent workspace helper present.

Both pinned revisions passed 80 ordered index scans each. The reference assertions also check point reads and document fields, including a nested object and a longer string.
