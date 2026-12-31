# craft-owner-only

Files and folders that only their user can use: on Windows as the modes `0600` and `0700` make them on Unix, and on
macOS without the access control list that a folder gives new files.

`craft_platform::owner_only` is this crate under another name.

## Windows

A file that Windows creates without an access list of its own gets the list of its folder, which can let other users
read it. The functions here give Windows a list of the user and SYSTEM only in the call that creates the file or folder.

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

## Linux and other Unix systems

`create_private_dir_where_kept` and `create_private_dir_all_where_kept` create folders with mode `0700`, and
`restrict_to_owner_where_kept` sets the mode of an existing file or folder to `0600` or `0700`. FAT32 and exFAT keep no
modes, and the three functions succeed there. The same three names exist on Windows and macOS.

The three functions edit no access list themselves. On a volume with NFSv4 access lists, an entry for a
named user can still let that user in after the call succeeds, for example on ZFS on FreeBSD with the property
`aclmode=passthrough`.

## macOS

A folder's access control list can give every file and folder created in it entries for other accounts, and those count
besides the mode bits. These functions are for macOS:

| Function | What it does |
|---|---|
| `create_private_dir_where_kept`, `create_private_dir_all_where_kept` | A folder with mode `0700` and no list, or a folder and its missing parents |
| `open_new_file_without_list` | An empty file with mode `0600` and no list, open for writing |
| `replace_if_listed` | Replaces a new, empty file that got a list with one that has none |
| `restrict_to_owner_where_kept` | Makes an existing file or folder private: only its owner's mode bits, and no list |
| `remove_access_list`, `remove_access_list_of` | Removes the whole list of a file or folder, by its path or while it is open |
| `remove_access_list_opened_at` | Removes the whole list of an open file, by the path or link it was opened at |
| `remove_access_list_if_private` | The same for a file whose mode lets only its owner use it. Another file keeps its list, which can refuse an account what the mode allows |
| `remove_access_list_that_allows` | Removes the whole list of a file or folder, by its path, when an entry allows an account something or the list can't be read. A list whose entries only refuse stays. On a volume that keeps no lists, the file or folder stays as it is |
| `has_access_list` | Whether a file or folder has entries |

exFAT and FAT32 keep no lists, and these functions succeed there. `remove_access_list` does not change the mode bits,
and a program that already has the file open can still read it. The file returned by `open_new_file_without_list`
never had a list. An empty file with the folder's list can be at the path briefly before it is replaced.
