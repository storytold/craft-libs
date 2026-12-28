//! Servers that count the connections that have not signed in together with their clients, or not at all.

use std::net::TcpListener;

pub fn uncounted(listener: &TcpListener) {
    for stream in listener.incoming() {
        serve(stream);
    }
}

pub fn counted_together(server: Server) {
    let start = move || {
        for stream in server.listener.incoming().flatten() {
            let Some(permit) = server.limiter.try_acquire() else { continue };
            serve((stream, permit));
        }
    };
    start();
}

impl Server {
    fn retries(&self) {
        for stream in accepted(self.listener.incoming(), pause) {
            serve(stream);
        }
    }
}

trait Listens {
    fn listen(&self, listener: &TcpListener) {
        for stream in listener.incoming() {
            serve(stream);
        }
    }
}

// The place is taken outside the loop, once for all connections.
pub fn admitted_once(listener: &TcpListener, connections: &Connections) {
    let _seat = connections.admit(|| {});
    for stream in listener.incoming() {
        serve(stream);
    }
}

pub fn admitted_in_tests(listener: &TcpListener, connections: &Connections) {
    for stream in listener.incoming().flatten() {
        #[cfg(test)]
        let _seat = connections.admit_tcp(&stream);
        match mode() {
            #[cfg(test)]
            Mode::Counted => drop(connections.admit_tcp(&stream)),
            _ => serve(stream),
        }
    }
}

pub fn discarded_places(listener: &TcpListener, connections: &Connections) {
    for stream in listener.incoming().flatten() {
        let _ = connections.admit_tcp(&stream);
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        let _: Result<Seat, Refused> = connections.admit_tcp(&stream);
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        let (_) = connections.admit_tcp(&stream);
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        _ = connections.admit_tcp(&stream);
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        connections.admit_tcp(&stream);
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        connections.admit_tcp(&stream).ok();
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        Connections::admit_tcp(connections, &stream).is_ok();
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        drop(connections.admit_tcp(&stream));
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        std::mem::drop(connections.admit_tcp(&stream));
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        connections.admit_tcp(&stream).unwrap();
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        connections.admit_tcp(&stream).expect("a waiting place");
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        {
            connections.admit_tcp(&stream)
        };
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        let settings = ModeSettings {
            #[cfg(test)]
            seat: connections.admit_tcp(&stream),
        };
        serve(stream);
    }
}

pub fn places_dropped_with_the_answer(listener: &TcpListener, connections: &Connections) -> Result<(), Refused> {
    for stream in listener.incoming().flatten() {
        connections.admit_tcp(&stream)?;
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        if connections.admit_tcp(&stream).is_err() {
            continue;
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        let admitted = connections.admit_tcp(&stream).ok().is_some();
        serve((stream, admitted));
    }
    for stream in listener.incoming().flatten() {
        if let Some(why) = connections.admit_tcp(&stream).err() {
            refuse(stream, why);
            continue;
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        let Ok(_) = connections.admit_tcp(&stream) else { continue };
        serve(stream);
    }
    Ok(())
}

pub fn places_lost_in_a_branch(listener: &TcpListener, connections: &Connections, counted: bool) {
    for stream in listener.incoming().flatten() {
        let _ = if counted { connections.admit_tcp(&stream) } else { continue };
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        let _ = match counted {
            true => connections.admit_tcp(&stream),
            false => continue,
        };
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        let _ = connections.admit_tcp(&stream).map_err(report);
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Err(why) = connections.admit_tcp(&stream) {
            refuse(stream, why);
            continue;
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) => (),
            Err(why) => report(why),
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream).ok() {
            None => continue,
            Some(_) => report_admitted(),
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            report_admitted();
        }
        serve(stream);
    }
    // The thread can outlast the arm, and the place with it.
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) => spawn(move || serve(stream)),
            Err(_) => refuse(stream),
        }
    }
    // The first condition ends before there is a place.
    for stream in listener.incoming().flatten() {
        if ready(&stream) && let Ok(_) = connections.admit_tcp(&stream) {
            report_admitted();
        }
        serve(stream);
    }
}
