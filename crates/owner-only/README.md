# craft-owner-only

Files and folders on Windows that only their user can use, as the modes `0600` and `0700` make them on Unix. A file
that Windows creates without an access list of its own gets the list of its folder, which can let other users read it.
The functions here give Windows a list of the user and SYSTEM only in the call that creates the file or folder.

`craft_platform::owner_only` is this crate under another name.

| Function | What it creates |
|---|---|
| `create_private_file_for_current_user`, `create_private_file`, `create_private_file_unsynced` | A file with its contents |
| `open_new_private_file` | An empty file, open for writing |
| `create_private_dir` | A folder whose files inherit its list |
| `open_new_private_file_where_kept` | An empty file, open for writing, on any volume |
| `create_private_dir_where_kept`, `create_private_dir_all_where_kept` | A folder, or a folder and its missing parents, on any volume |

## Volumes that keep no access lists

FAT32 and exFAT keep no access lists. There the functions whose name ends in `_where_kept` create an ordinary file or
folder, and all others fail and leave nothing behind. Use the others for a credential, such as a token.

The `_where_kept` functions ask the volume whether it keeps access lists (`GetVolumeInformationByHandleW`). On a volume
that does, or that gives no answer, a file or folder that did not get its list is removed and the call fails.
