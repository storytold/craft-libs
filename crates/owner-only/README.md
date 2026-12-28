# craft-owner-only

Files and folders on Windows that only their user can use, as the modes `0600` and `0700` make them on Unix. A file
that Windows creates without an access list of its own gets the list of its folder, which can let other users read it.
The functions here give Windows a list of the user and SYSTEM only in the call that creates the file or folder.

`craft_platform::owner_only` is this crate under another name.

| Function | What it does |
|---|---|
| `create_private_file_for_current_user`, `create_private_file`, `create_private_file_unsynced` | A file with its contents |
| `open_new_private_file` | An empty file, open for writing |
| `create_private_dir` | A folder whose files inherit its list |
| `open_new_private_file_where_kept` | An empty file, open for writing, on any volume |
| `create_private_dir_where_kept`, `create_private_dir_all_where_kept` | A folder, or a folder and its missing parents, on any volume |
| `restrict_to_owner` | Makes an existing file private |
| `restrict_to_owner_where_kept` | Makes an existing file or folder private; one on a volume that keeps no access lists stays as it is |
| `check_private_where_kept` | Checks that an open file is private or on a volume that keeps no access lists |

## Volumes that keep no access lists

FAT32 and exFAT keep no access lists. Only the `_where_kept` functions that create a file or folder give you an
ordinary one there. When creating a file or folder, they ask the volume whether it keeps access lists only if the
new file or folder did not get its list. If the volume keeps access lists or gives no answer, the call fails and
removes the new file or folder. Use the strict creation functions for credentials.
