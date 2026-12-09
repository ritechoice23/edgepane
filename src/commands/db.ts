import { invoke } from "@tauri-apps/api/core";
import { clearStore } from "../lib/replhistory.ts";
import type {
  DbBuildArgs,
  DbBuildKind,
  DbConnectOpts,
  DbCsvHead,
  DbDatabase,
  DbDescribe,
  DbDetectOut,
  DbEngine,
  DbExportReq,
  DbFilter,
  DbImportReq,
  DbKeyVal,
  DbObjectKind,
  DbProcess,
  DbQOut,
  DbQueryReq,
  DbRowsReq,
  DbSavedQuery,
  DbSessionInfo,
  DbTree,
  DbUser,
  DbValue,
  DbReplication,
  DbReplLog,
  DbReplOp,
  DbVariables,
} from "../types/db.ts";

export const dbCommands = {
  dbDetect: (id: string) => invoke<DbDetectOut>("db_detect", { id }),
  dbConnect: (id: string, engine: DbEngine, opts: DbConnectOpts = {}) => invoke<DbSessionInfo>("db_connect", { id, engine, opts }),
  dbDisconnect: (id: string, engine: DbEngine) => {
    // replication history and events can quote server errors; do not keep them once the database is disconnected
    clearStore(`${id}:${engine}`);
    return invoke<void>("db_disconnect", { id, engine });
  },
  dbForgetSaved: (id: string, engine: DbEngine) => invoke<void>("db_forget_saved", { id, engine }),
  dbRemoveAccess: (id: string, engine: DbEngine) => {
    clearStore(`${id}:${engine}`);
    return invoke<void>("db_remove_access", { id, engine });
  },
  dbSetReadonly: (id: string, engine: DbEngine, readonly: boolean) => invoke<void>("db_set_readonly", { id, engine, readonly }),
  dbDatabases: (id: string, engine: DbEngine) => invoke<DbDatabase[]>("db_databases", { id, engine }),
  dbTree: (id: string, engine: DbEngine, db: string) => invoke<DbTree>("db_tree", { id, engine, db }),
  dbDescribe: (id: string, engine: DbEngine, db: string, schema: string, table: string) => invoke<DbDescribe>("db_describe", { id, engine, db, schema, table }),
  dbObjectSource: (id: string, engine: DbEngine, db: string, schema: string, kind: DbObjectKind, name: string) =>
    invoke<string>("db_object_source", { id, engine, db, schema, kind, name }),
  dbRows: (id: string, engine: DbEngine, req: DbRowsReq) => invoke<DbQOut>("db_rows", { id, engine, req }),
  dbCount: (id: string, engine: DbEngine, db: string, schema: string, table: string, filters: DbFilter[]) =>
    invoke<number>("db_count", { id, engine, db, schema, table, filters }),
  dbQuery: (id: string, engine: DbEngine, req: DbQueryReq) => invoke<DbQOut>("db_query", { id, engine, req }),
  dbCancel: (id: string, engine: DbEngine, tab: string) => invoke<void>("db_cancel", { id, engine, tab }),
  dbBuild: (engine: DbEngine, kind: DbBuildKind, args: DbBuildArgs) => invoke<string[]>("db_build", { engine, kind, args }),
  dbRowUpdate: (id: string, engine: DbEngine, db: string, schema: string, table: string, key: DbKeyVal[], changes: DbKeyVal[]) =>
    invoke<number>("db_row_update", { id, engine, db, schema, table, key, changes }),
  dbRowInsert: (id: string, engine: DbEngine, db: string, schema: string, table: string, values: DbKeyVal[]) =>
    invoke<number>("db_row_insert", { id, engine, db, schema, table, values }),
  dbRowDelete: (id: string, engine: DbEngine, db: string, schema: string, table: string, keys: DbKeyVal[][]) =>
    invoke<number>("db_row_delete", { id, engine, db, schema, table, keys }),
  dbUsers: (id: string, engine: DbEngine) => invoke<DbUser[]>("db_users", { id, engine }),
  dbGrants: (id: string, engine: DbEngine, user: string, host: string) => invoke<string[]>("db_grants", { id, engine, user, host }),
  dbProcesses: (id: string, engine: DbEngine) => invoke<DbProcess[]>("db_processes", { id, engine }),
  dbKill: (id: string, engine: DbEngine, pid: number) => invoke<void>("db_kill", { id, engine, pid }),
  dbVariables: (id: string, engine: DbEngine) => invoke<DbVariables>("db_variables", { id, engine }),
  dbReplication: (id: string, engine: DbEngine) => invoke<DbReplication>("db_replication", { id, engine }),
  dbReplicationLog: (id: string, engine: DbEngine) => invoke<DbReplLog>("db_replication_log", { id, engine }),
  dbReplicationOp: (id: string, engine: DbEngine, op: DbReplOp, arg = "") => invoke<void>("db_replication_op", { id, engine, op, arg }),
  dbExportTable: (id: string, engine: DbEngine, req: DbExportReq) => invoke<number>("db_export_table", { id, engine, req }),
  dbWriteFile: (path: string, content: string) => invoke<void>("db_write_file", { path, content }),
  dbWriteXlsx: (path: string, columns: string[], types: string[], rows: DbValue[][]) => invoke<void>("db_write_xlsx", { path, columns, types, rows }),
  dbQueriesList: (id: string, engine: DbEngine) => invoke<DbSavedQuery[]>("db_queries_list", { id, engine }),
  dbQuerySave: (id: string, engine: DbEngine, query: DbSavedQuery) => invoke<DbSavedQuery>("db_query_save", { id, engine, query }),
  dbQueryDelete: (id: string, engine: DbEngine, queryId: string) => invoke<void>("db_query_delete", { id, engine, queryId }),
  dbCsvHead: (path: string, delimiter: string) => invoke<DbCsvHead>("db_csv_head", { path, delimiter }),
  dbImportCsv: (id: string, engine: DbEngine, req: DbImportReq) => invoke<number>("db_import_csv", { id, engine, req }),
  dbBackup: (id: string, engine: DbEngine, db: string, path: string) => invoke<void>("db_backup", { id, engine, db, path }),
  dbRestore: (id: string, engine: DbEngine, db: string, path: string) => invoke<void>("db_restore", { id, engine, db, path }),
};
