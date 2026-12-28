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

// The code with the place names the connection, and the connection is served after the place has gone.
pub fn places_gone_before_the_connection_is_served(listener: &TcpListener, connections: &Connections) {
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) => report(stream.peer_addr()),
            Err(_) => continue,
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            report(&stream);
        }
        spawn(move || serve(stream));
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) => println!("{:?}", stream),
            Err(_) => continue,
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        let address = match connections.admit_tcp(&stream) {
            Ok(_) => address(&stream),
            Err(_) => continue,
        };
        serve((stream, address));
    }
    for stream in listener.incoming().flatten() {
        {
            if let Ok(_) = connections.admit_tcp(&stream) && known(&stream) {
                report(stream.id);
            }
        }
        async { serve(stream).await }.await;
    }
}

pub fn places_lost_in_code_that_runs_later(listener: &TcpListener, connections: &Connections) {
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) => spawn(async move { serve(stream).await }),
            Err(_) => refuse(stream),
        }
    }
    for stream in listener.incoming().flatten() {
        if let Admitted = connections.admit_tcp(&stream) {
            report_admitted();
        }
        serve(stream);
    }
}

pub fn places_with_another_connection(listener: &TcpListener, connections: &Connections) {
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            let stream = connect();
            serve(stream);
        }
        spawn(move || serve(stream));
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) => match mode() {
                #[cfg(test)]
                Mode::Plain => serve(stream),
                _ => report_admitted(),
            },
            Err(_) => refuse(stream),
        }
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            (move |stream| serve(stream))(connect());
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) && let Some(stream) = last_served() {
            serve(stream);
        }
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) if let Some(stream) = last_served() => report(stream),
            _ => continue,
        }
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) => report(TcpStream::peer_addr(&stream)),
            Err(_) => continue,
        }
    }
    // The new value can be the same connection.
    for stream in listener.incoming().flatten() {
        let stream = match connections.admit_tcp(&stream) {
            Ok(_) => stream.try_clone(),
            Err(_) => continue,
        };
        serve(stream);
    }
}

pub fn places_lost_when_an_inner_loop_ends(listener: &TcpListener, connections: &Connections) {
    for stream in listener.incoming().flatten() {
        loop {
            if let Ok(_) = connections.admit_tcp(&stream) {
                println!("{:?}", stream);
                break;
            }
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        'tries: while waiting() {
            match connections.admit_tcp(&stream) {
                Ok(_) => {
                    println!("{:?}", stream);
                    break 'tries;
                }
                Err(_) => continue,
            }
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        for _ in tries() {
            if let Ok(_) = connections.admit_tcp(&stream) {
                println!("{:?}", stream);
                break;
            }
        }
        serve(stream);
    }
}

pub fn places_lost_when_a_labeled_block_ends(listener: &TcpListener, connections: &Connections) {
    for stream in listener.incoming().flatten() {
        'served: {
            if let Ok(_) = connections.admit_tcp(&stream) {
                serve(&stream);
                break 'served;
            }
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        'served: {
            if let Ok(_) = connections.admit_tcp(&stream) {
                serve(&stream);
                break 'served;
            }
        };
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            'served: {
                serve(&stream);
                break 'served;
            }
        }
        serve(stream);
    }
    'accept: for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            serve(&stream);
            'served: {
                if ready() {
                    break 'served;
                }
                continue 'accept;
            }
        }
        serve(stream);
    }
}

// The connection is given away with its place in code that may not run, and served without one otherwise.
pub fn places_used_in_code_that_may_not_run(listener: &TcpListener, connections: &Connections) {
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            if local() {
                serve(stream);
                continue;
            }
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            match mode() {
                Mode::Local => {
                    serve(stream);
                    continue;
                }
                Mode::Remote => report_admitted(),
            }
        }
        serve(stream);
    }
    'accept: for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            while waiting() {
                serve(stream);
                continue 'accept;
            }
        }
        serve(stream);
    }
    'accept: for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            for _ in tries() {
                serve(stream);
                continue 'accept;
            }
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            let Some(mode) = mode() else {
                serve(stream);
                continue;
            };
            report(mode);
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            let _ = local() && {
                serve(stream);
                continue;
            };
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) && local() {
            serve(stream);
            continue;
        }
        serve(stream);
    }
    for stream in listener.incoming().flatten() {
        match connections.admit_tcp(&stream) {
            Ok(_) if local() => {
                serve(stream);
                continue;
            }
            _ => report_unserved(),
        }
        serve(stream);
    }
    // The other branch leaves the inner loop only.
    'accept: for stream in listener.incoming().flatten() {
        if let Ok(_) = connections.admit_tcp(&stream) {
            loop {
                if local() {
                    serve(stream);
                    continue 'accept;
                } else {
                    break;
                }
            }
        }
        serve(stream);
    }
}
