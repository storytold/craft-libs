//! Servers that give each connection a place, loops over something else, and servers of tests.

use std::net::TcpListener;

pub fn admits_tcp(listener: &TcpListener, connections: &Connections) {
    for stream in listener.incoming().flatten() {
        let Ok(seat) = connections.admit_tcp(&stream) else { continue };
        serve((stream, seat));
    }
}

pub fn admits(listener: &TcpListener, connections: &Connections) {
    for stream in accepted(listener.incoming(), pause) {
        match connections.admit(close(&stream)) {
            Ok(seat) => serve((stream, seat)),
            Err(why) => refuse(stream, why),
        }
    }
}

pub fn admits_or_ends(listener: &TcpListener, connections: &Connections) -> Result<(), Refused> {
    for stream in listener.incoming().flatten() {
        let seat = connections.admit_tcp(&stream)?;
        serve((stream, seat));
    }
    for stream in listener.incoming().flatten() {
        let seat = connections.admit_tcp(&stream);
        if seat.is_err() {
            continue;
        }
        serve((stream, seat));
    }
    Ok(())
}

pub fn admits_in_a_branch(listener: &TcpListener, connections: &Connections, counted: bool) {
    for stream in listener.incoming().flatten() {
        let seat = if counted { connections.admit_tcp(&stream) } else { continue };
        serve((stream, seat));
    }
    for stream in listener.incoming().flatten() {
        if let Ok(seat) = connections.admit_tcp(&stream).map_err(report) {
            serve((stream, seat));
        }
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Err(why) => refuse(stream, why),
            admitted => serve((stream, admitted)),
        }
    }
    for stream in listener.incoming().flatten() {
        if let Err(why) = connections.admit_tcp(&stream).map(|seat| serve((stream, seat))) {
            report(why);
        }
    }
}

// The value that a `match` or an `if let` takes apart lives until the arm ends, with or without a name.
pub fn admits_until_the_arm_ends(listener: &TcpListener, connections: &Connections, ready: bool) {
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream).ok() {
            None => continue,
            Some(_) => serve(stream),
        }
    }
    for stream in listener.incoming().flatten() {
        match Connections::admit_tcp(connections, &stream) {
            Err(why) => refuse(stream, why),
            _ => serve(stream),
        }
    }
    for stream in listener.incoming().flatten() {
        if ready && let Ok(_) = connections.admit_tcp(&stream) {
            serve(stream);
        }
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) if serve(&stream) => (),
            _ => report_unserved(),
        }
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) && serve(&stream) {
            report_served();
        }
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) && ready && serve(&stream) {
            report_served();
        }
    }
}

// An uppercase name keeps the place too.
pub fn admits_in_uppercase(listener: &TcpListener, connections: &Connections) -> Result<(), Refused> {
    for stream in listener.incoming().flatten() {
        let SEAT = connections.admit_tcp(&stream)?;
        serve((stream, SEAT));
    }
    for stream in listener.incoming().flatten() {
        let Ok(SEAT) = connections.admit_tcp(&stream) else { continue };
        serve((stream, SEAT));
    }
    Ok(())
}

pub async fn admits_while_code_runs_on_the_spot(listener: &TcpListener, connections: &Connections) {
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) => serve_now!(stream),
            Err(_) => continue,
        }
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            assert!(serve(&stream));
        }
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) => async { serve(stream).await }.await,
            Err(_) => continue,
        }
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) => (move || serve(stream))(),
            Err(_) => continue,
        }
    }
}

// The code after the place only closes the connection, or runs for one that got no place.
pub fn admits_until_the_connection_is_served(listener: &TcpListener, connections: &Connections, local: bool) {
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            serve(&stream);
        }
        stream.shutdown(Shutdown::Both);
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) => {
                serve(&stream);
                continue;
            }
            Err(why) => report(why),
        }
        refuse(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            serve(&stream);
            continue;
        }
        refuse(stream);
    }
    for stream in listener.incoming().flatten() {
        if local {
            if let Ok(_) = connections.admit_tcp(&stream) {
                serve(&stream);
            }
            continue;
        }
        refuse(stream);
    }
    for stream in listener.incoming().flatten() {
        if local {
            if let Ok(_) = connections.admit_tcp(&stream) {
                serve(stream);
            }
        } else {
            refuse(stream);
        }
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit(|| stream.shutdown(Shutdown::Both)) {
            serve(&stream);
        }
        drop(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            serve(&stream);
        }
        let stream = log_stream();
        report(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            serve(&stream);
        }
        match mode() {
            #[cfg(test)]
            Mode::Plain => serve(stream),
            _ => report_served(),
        }
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            serve(&stream);
        }
        others().for_each(|stream| report(stream));
        for stream in others() {
            report(stream);
        }
        if let Some(stream) = last_served() {
            report(stream);
        }
        match last_refused() {
            Some(stream) => report(stream),
            None => continue,
        }
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            match serve(&stream) {
                Ok(()) => continue,
                Err(why) => {
                    if why.is_fatal() {
                        return;
                    } else {
                        continue;
                    }
                }
            }
        }
        refuse(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            serve(&stream);
        }
        if let Some(stream) = last_served() && ready(&stream) {
            report(stream);
        }
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            serve(&stream);
        }
        while let Some(stream) = next_served() {
            report(stream);
        }
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            serve(&stream);
        }
        match last_refused() {
            Some(_) if let Some(stream) = last_served() => report(stream),
            _ => continue,
        }
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            serve(&stream);
        }
        let _ = TcpStream::shutdown(&stream, Shutdown::Both);
    }
}

pub fn admits_by_path(listener: &TcpListener, connections: &Connections) {
    for stream in listener.incoming().flatten() {
        let Ok(seat) = Connections::admit_tcp(connections, &stream) else { continue };
        serve((stream, seat));
    }
    #[cfg(test)]
    for stream in listener.incoming() {
        serve(stream);
    }
    match mode() {
        #[cfg(test)]
        Mode::Plain => {
            for stream in listener.incoming() {
                serve(stream);
            }
        }
        _ => {}
    }
    let mode = ModeSettings {
        #[cfg(test)]
        plain: {
            for stream in listener.incoming() {
                serve(stream);
            }
        },
    };
}

impl Service {
    #[cfg(test)]
    const SERVE_TEST: fn(&TcpListener) = |listener| {
        for stream in listener.incoming() {
            serve(stream);
        }
    };

    fn answer(&mut self) {
        for (id, request) in self.incoming() {
            self.send(id, request);
        }
    }
}

pub fn places_until_the_code_leaves(listener: &TcpListener, connections: &Connections) {
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) if {
                serve(&stream);
                continue;
            } => (),
            _ => (),
        }
        refuse(stream);
    }
    'accept: for stream in listener.incoming().flatten() {
        loop {
            if let Ok(_) = connections.admit_tcp(&stream) {
                serve(&stream);
                continue 'accept;
            }
        }
        refuse(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            serve(&stream);
            break;
        }
        refuse(stream);
    }
    // The `break` before the first row leaves the outer loop.
    for stream in listener.incoming().flatten() {
        for row in {
            if let Ok(_) = connections.admit_tcp(&stream) {
                serve(&stream);
                break;
            }
            rows()
        } {
            report(row);
        }
        refuse(stream);
    }
    'accept: for stream in listener.incoming().flatten() {
        'served: {
            if let Ok(_) = connections.admit_tcp(&stream) {
                serve(&stream);
                continue 'accept;
            }
            report_unserved();
        }
        refuse(stream);
    }
    'accept: for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            'served: {
                serve(&stream);
                continue 'accept;
            }
        }
        refuse(stream);
    }
}

pub fn places_in_a_block_that_only_tests_leave(listener: &TcpListener, connections: &Connections) {
    'accept: for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            'served: {
                serve(&stream);
                #[cfg(test)]
                break 'served;
                match mode() {
                    #[cfg(test)]
                    Mode::Plain => break 'served,
                    _ => report_served(),
                }
                continue 'accept;
            }
        }
        refuse(stream);
    }
}

pub fn places_on_each_branch(listener: &TcpListener, connections: &Connections, local: bool) {
    // No connection with a place comes to the code after the `match`.
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) if local => {
                serve(stream);
                continue;
            }
            Err(why) => report(why),
            Ok(_) => continue,
        }
        refuse(stream);
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) if local => {
                serve(stream);
                continue;
            }
            Ok(_) => continue,
            _ => report_unserved(),
        }
        refuse(stream);
    }
    'accept: for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            loop {
                if local {
                    serve(stream);
                    continue 'accept;
                } else {
                    continue 'accept;
                }
            }
        }
        refuse(stream);
    }
    'accept: for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            loop {
                if local {
                    serve_local(stream);
                    continue 'accept;
                } else {
                    serve(stream);
                    continue 'accept;
                }
            }
        }
        refuse(stream);
    }
    'accept: for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            loop {
                match mode() {
                    Mode::Local => {
                        serve_local(stream);
                        continue 'accept;
                    }
                    Mode::Remote => {
                        serve(stream);
                        continue 'accept;
                    }
                }
            }
        }
        refuse(stream);
    }
}

pub fn edges(graph: &Graph) {
    for edge in graph.incoming(NODE) {
        visit(edge);
    }
}

pub fn one_browser(listener: &TcpListener) {
    // server/waiting-places: allow(one connection is served at a time and none signs in)
    for stream in listener.incoming() {
        serve(stream);
    }
}

pub fn one_browser_on_lines(listener: &TcpListener) {
    // server/waiting-places: allow(one connection is served at a time and none signs in)
    for stream in listener
        .incoming()
        .flatten()
    {
        serve(stream);
    }
}

#[cfg(any(test, feature = "testing"))]
pub fn stand_in(listener: &TcpListener) {
    for stream in listener.incoming() {
        serve(stream);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        for stream in listener().incoming() {
            assert!(stream.is_ok(), "{stream:?}");
        }
    }
}
