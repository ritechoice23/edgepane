# Database replication, sharding and clustering — plan

Status: proposal. Nothing here is built yet.

## Where we are today

- `db.rs` (1.4k lines) + `dbsql.rs` + `dbqueries.rs`: a single-server explorer for **MySQL/MariaDB and PostgreSQL**.
- Connection model: SSH connection → port-forward → `sqlx` pool, one `DbSession` per `(ssh connection id, engine)`
  (`DbState.sessions`). Sign-in is either the auto-created `edgepane_admin` account (via sudo + local socket) or saved credentials in the vault.
- Already useful building blocks: processes/kill/variables (`Admin.tsx` Tools), backup & restore, `backups.rs` (cron-scheduled dumps),
  `fleet.rs` (run something on many servers, result per server, progress events), the alert rules in `observe.rs`, audit log (`store::audit_for`),
  read-only guard (`dbsql::classify`).
- What is missing: the app thinks of **one database on one server**. Replication, clusters and shards are **topologies across several servers**.
  Nothing models "these three servers are one thing", and nothing runs a multi-step, multi-server change safely.

## Scope and honest limits

| Topic | What "manage" can realistically mean in a desktop app |
|---|---|
| Replication (MySQL/MariaDB, PostgreSQL) | Full: observe, set up, repair, switch over. |
| Clustering | Galera, MySQL Group Replication / InnoDB Cluster, Patroni, repmgr: observe + guided node operations. We drive the cluster tool; we do not re-implement consensus. |
| Sharding | Neither MySQL nor PostgreSQL shards natively. Real options: **Citus** (PostgreSQL extension, full support), **native partitioning** (in-database, full support), **proxy routing** (ProxySQL/MySQL Router, observe + config). **Vitess is out of scope.** |
| Automatic failover | A desktop app is not always running, so it cannot be the failure detector. We do manual/guided failover and *install and monitor* a real HA agent (Patroni/repmgr/Orchestrator-style) rather than pretending to be one. |

## Design foundations (Phase 0 — everything else depends on this)

1. **Cluster model.** A `Cluster` is a named set of `Node`s; a node is `(saved server, engine, port, role)`. Persisted per user in
   `clusters.json` in the data folder (same pattern as `fleet.json` / `backups.json`). Roles are *observed*, never trusted from the file:
   primary, replica, galera member, coordinator, worker, etc.
2. **Many sessions at once.** `DbState` is already keyed by `(id, engine)`, so several nodes can be connected simultaneously. Add a
   `node_session(cluster, node)` helper that connects on demand (re-using the existing bootstrap/credentials flow per server).
3. **Operation runner (the important piece).** Every mutating action is built as a **plan**: ordered steps, each with the node it runs on,
   the exact SQL or shell it will run, a pre-check, a post-check, and a rollback note. The UI always shows the plan first (dry run),
   requires confirmation (typed confirmation for failover/promote/drop-replication), then executes with streamed per-step progress
   (reuse the `fleet.rs` event pattern), stops on the first failed check, and writes every step to the audit log.
   Plan builders are **pure functions** (like `dbsql::build`) so they are unit-testable without a server.
4. **Replication user + secrets.** Create a dedicated `edgepane_repl` account per cluster with a random password kept in the vault, never in a
   plan preview or log. `pg_hba.conf` / host grants limited to the peer node IPs.
5. **Module layout.** Keep `db.rs` from growing: new `src-tauri/src/cluster/{mod,model,ops,mysql,pg,galera,citus}.rs`; frontend
   `src/views/cluster/*`, `src/types/cluster.ts`, `src/commands/cluster.ts`. Surface as its own app window (`clusters` in
   `os/registry.tsx`, like Backups/FleetApply) with a topology canvas, plus a link from the Database app's server list.
6. **Preflight checks** shared by all features: node reachability from node to node (not just from the desktop), version compatibility,
   clock skew, disk space, binary-log / WAL settings, required privileges.

## Phases

Each phase ships on its own and is useful without the next one.

### Phase 1 — See the topology (read-only, low risk)
- Auto-detect topology from a connected node and follow it to the others.
  - MySQL/MariaDB: `SHOW REPLICA STATUS` / `SHOW SLAVE STATUS`, `SHOW REPLICAS`, GTID positions, `Seconds_Behind_Source`, IO/SQL thread errors,
    semi-sync status, binlog format/retention.
  - PostgreSQL: `pg_stat_replication`, `pg_stat_wal_receiver`, `pg_replication_slots` (flag **inactive slots retaining WAL** — a classic disk-filler),
    `pg_current_wal_lsn` vs replay LSN, `synchronous_standby_names`, publications/subscriptions.
- Topology graph with lag, state and role per node; lag history sparkline.
- Alert rules for the existing alert system: replication stopped, lag over N seconds, slot retaining more than N GB, split-brain (two writable primaries).
- Acceptance: pointing at a 1-primary/2-replica lab shows the right graph and raises each alert when we break it on purpose.

### Phase 2 — Set up and repair replication
- **MySQL/MariaDB async replication** wizard: pick primary + replica, preflight (server-id, `log_bin`, GTID mode, binlog format), create the repl user,
  seed the replica (logical dump with `--source-data`/`--master-data` for small data; `mariabackup`/`xtrabackup`/CLONE plugin for large), `CHANGE REPLICATION SOURCE TO`,
  start, verify. Also: stop/start, skip one error (GTID-aware), re-sync a replica, semi-sync on/off, delayed replica, replication filters.
- **PostgreSQL streaming replication** wizard: `wal_level`, `max_wal_senders`, replication slot, `pg_hba.conf` entry, `pg_basebackup -R`, `standby.signal`,
  `primary_conninfo`, optional synchronous standby; verify in `pg_stat_replication`. Also: add/remove standby, drop slot, change sync mode, `pg_rewind` to re-attach a stale node.
- **PostgreSQL logical replication** (publications/subscriptions): mostly pure SQL, so it is cheap and valuable (selective tables, zero-downtime upgrades).
- Acceptance: build a primary→replica pair from two blank servers in under five minutes; break and repair it from the UI.

### Phase 3 — Switchover and failover (guided, never automatic from the app)
- **Planned switchover**: refuse unless lag is ~0 and GTID/LSN positions match; make old primary read-only, wait for catch-up, promote target, re-point the other replicas, demote the old primary.
- **Failover (primary is gone)**: pick the most advanced replica (compare GTID sets / LSNs), show what writes may be lost, promote (`pg_promote()` / `RESET REPLICA ALL` + `read_only=OFF`), re-point the rest, record the old primary as "must be rebuilt or rewound".
- Fence the old primary before promoting where possible (stop service over SSH) to prevent split-brain.
- Optionally move a floating address / update a proxy backend; we only do what we can verify.

### Phase 4 — Clusters
- **Galera (MariaDB / Percona XtraDB)**: `wsrep_%` status: size, local state, flow-control pauses, cert failures, per-node ready/connected; add node (SST/IST choice), remove node,
  safe bootstrap helper that reads `grastate.dat` `safe_to_bootstrap` and refuses to bootstrap the wrong node; recover after full outage.
- **MySQL Group Replication / InnoDB Cluster**: `performance_schema.replication_group_members`, primary election, add/remove instance.
- **Patroni and repmgr** (PostgreSQL): read state from the Patroni REST API (`/cluster`) or `repmgr cluster show`, then drive switchover/failover through `patronictl` / `repmgr standby switchover`.
  Installer/config generator for a 3-node Patroni+etcd setup is a stretch goal inside this phase.
- **Routing layer**: ProxySQL / HAProxy / PgBouncer detection, show backends and health, read/write split rules, drain a node before maintenance.

### Phase 5 — Sharding and partitioning
- **Native partitioning manager** (both engines, no extra software): list partitioned tables, create range/list/hash partitions, attach/detach, split/merge,
  retention jobs that drop old partitions, and a "convert this table" wizard with a size/lock-time warning.
- **Citus**: install/enable extension, add/remove worker, `create_distributed_table` / reference tables / colocation, shard map and size per worker,
  `rebalance_table_shards` with progress. This is the one engine where "sharding" is a first-class, supportable feature.
- **Application-level sharding** (MySQL): no magic; provide a shard-key advisor (cardinality/skew from table stats), cross-shard schema diff, and routing-rule view for ProxySQL. Documented as advisory.
- Vitess, MongoDB sharding, Redis Cluster: not in this phase (see open questions).

### Phase 6 — Operations around all of it
- **Point-in-time recovery**: PostgreSQL WAL archiving + base backups; MySQL binlog retention + replay to a timestamp. Integrates with `backups.rs` (physical backups beside logical dumps).
- Cross-node **schema diff / migration runner** (run a migration on primary, confirm it replicated, report per node).
- **User/grant consistency** check across nodes.
- Rolling **minor-version upgrade** orchestrator (replicas first, switchover, then old primary).
- Config **tuning templates** per role (replica vs primary vs Galera), applied through the existing config editor with a diff.
- Health report export.

## Testing strategy

- Pure plan/SQL/script builders: Rust unit tests next to the code (as with `dbsql`), including quoting/injection cases for every identifier and path that ends up in a script.
- A **docker-compose lab** in `scripts/lab/` (MariaDB primary+replica, Postgres primary+standby, 3-node Galera, Citus coordinator+2 workers, SSH-enabled)
  so each phase has a real integration target. Run manually / in CI where Docker is available; not required for `npm test`.
- Failure drills per phase: kill the primary, stall a replica, fill a slot, partition the network — the UI must show the truth and the plan must refuse unsafe steps.
- TypeScript: pure helpers (lag formatting, topology layout, plan diffing) get `node --test` coverage like the existing `*.test.ts` files.

## Safety rules for every operation

- Dry-run plan first; typed confirmation for anything that can lose writes or change which node is primary.
- Refuse (don't just warn) when a precheck fails: lagging replica, mismatched versions, no recent backup for destructive steps.
- No secrets in plans, logs or the audit trail; replication passwords live only in the vault.
- Everything audited per server via `store::audit_for`, with the plan id so a multi-step change is traceable.
- The existing read-only toggle also blocks cluster mutations.

## Suggested order and rough size

| Phase | Size | Notes |
|---|---|---|
| 0 Foundations | M | Cluster model, operation runner, window shell. Do not skip. |
| 1 Observe | M | Ships alone, immediately useful, safe. **Start here after Phase 0.** |
| 2 Replication setup | L | MySQL first, then PG streaming, then PG logical. |
| 3 Switchover/failover | M | Needs Phase 2 lab to test properly. |
| 4 Clusters | L | Galera first (most common on small fleets), then Patroni. |
| 5 Sharding/partitioning | M–L | Partitioning first (broadest value), then Citus. |
| 6 Operations | L | Pick items as needed. |

## Open questions (defaults in bold)

1. Engines beyond MySQL/MariaDB/PostgreSQL — Redis (replication/Sentinel/Cluster) and MongoDB (replica sets/sharding)? **Not now; revisit after Phase 3.**
2. Will nodes always be separate servers already added in the app? **Yes — a node is a saved server; no manual host entry.**
3. Automatic failover wanted? **No: guided only, plus installing/monitoring Patroni/repmgr in Phase 4.**
4. First cluster technology to support: **Galera**, or Patroni/PostgreSQL first?
5. Sharding priority: **partitioning, then Citus**; confirm Citus is actually relevant to your users.
6. Commit or branch the current uncommitted work (it touches `db.rs`, `commands.rs`, `store.rs`, `api.ts`) before Phase 0 begins, to keep the cluster work reviewable.

---

# First slice: "Replication" tab (light)

Goal: on any connected MySQL/MariaDB or PostgreSQL server, answer "is replication configured here?", show its state and
configuration, and offer a few safe operations. No topology model, no setup wizard, no multi-server work yet (those are Phase 0/2+).
It reuses the existing session, so it needs no new connection logic.

## Backend: new `src-tauri/src/dbrepl.rs` (keeps `db.rs` from growing)

`db_replication(id, engine) -> ReplInfo` (read-only):

| | MySQL / MariaDB | PostgreSQL |
|---|---|---|
| Role | `SHOW REPLICA STATUS` (fall back to `SHOW SLAVE STATUS`) → replica; `SHOW REPLICAS`/`SHOW SLAVE HOSTS` or `log_bin=ON` → primary; neither → standalone | `pg_is_in_recovery()` → standby; rows in `pg_stat_replication` → primary; else standalone |
| Upstream | source host/port, IO + SQL thread state, seconds behind, last IO/SQL error, GTID/binlog position | `pg_stat_wal_receiver` (sender host, status, received/replayed LSN, replay delay) |
| Downstreams | replicas registered with this server | `pg_stat_replication` (client, state, sync state, write/flush/replay lag) |
| Config | `server_id`, `log_bin`, `binlog_format`, GTID mode, `read_only`, semi-sync, relay-log settings | `wal_level`, `max_wal_senders`, `max_replication_slots`, `synchronous_standby_names`, `hot_standby`, slots (`pg_replication_slots`), publications/subscriptions |
| Issues (computed) | thread stopped, last error present, lag over threshold, `read_only` off on a replica | inactive slot retaining WAL (size), replay paused, standby lagging, `wal_level` too low for replication |

`configured` = role is not standalone, or a publication/subscription exists. The parsing and issue rules are a **pure function**
over already-fetched rows, with Rust unit tests (stopped threads, errors, lag, inactive slot, standalone, MariaDB vs MySQL column names).

Light operations (each: audited via `audit`, blocked when the session is read-only, confirmed in the UI):
- MySQL/MariaDB: start / stop replica (both threads, or IO / SQL only).
- PostgreSQL: pause / resume WAL replay on a standby; drop an **inactive** replication slot (refuse if active).
- Explicitly not in this slice: setting up replication, promote, reset, skip error, changing configuration.

Privileges: the managed `edgepane_admin` account has everything. With saved credentials lacking `REPLICATION CLIENT` /
`pg_monitor`, return a clear "this account cannot read replication state" instead of an empty page.

## Frontend

- `src/types/db.ts`: `DbReplication` (+ node/slot/issue types). `src/commands/db.ts`: `dbReplication`, `dbReplicationOp`. Register both in `main.rs`.
- `src/views/db/Admin.tsx`: add a `replication` tab to `ToolsPanel` (next to connections / settings / backup), same refresh-every-5-seconds pattern as Connections.
  - Header: badge (Not configured / Primary / Replica / Primary + replica), overall health (OK / warning / error).
  - Cards: upstream (replica) or downstream list (primary), configuration table, issues list with the exact error text.
  - Buttons for the light operations, with `Confirm`; disabled with a tooltip in read-only mode.
  - "Not configured" state explains in one line what is missing (e.g. binary logging off) and links to nothing yet.

## Validation
- `cargo test` for the pure classifier, `cargo check`, `npm run typecheck`, `npm test`.
- Cannot be exercised end to end here: the app reaches databases through an SSH session to a real server. I will say so rather than claim a live check;
  the SQL shapes are checked against the engines' documented columns.

## Size
About one new Rust file (~300 lines), ~150 lines of TS/TSX, small CSS reuse of existing `db-card` / `table` styles.
