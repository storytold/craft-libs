# craft-unix-connect

`connect_unix(path, limit)` connects to a Unix socket and gives up after `limit`.

On Linux, `UnixStream::connect` waits while the server's queue of connections is full, with no limit. `connect_unix`
tries again every 5 milliseconds and returns a `TimedOut` error when the queue is still full at the limit. The stream that
it returns is a blocking one, as `UnixStream::connect` gives. Other systems refuse a connection to a full queue at once,
and `connect_unix` returns that error.

A path with a NUL character is an `InvalidInput` error, so a name outside the file system cannot be used.

The crate is empty on Windows and on the web.
