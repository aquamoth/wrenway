//! A browser on a simulated device: how a browser on the developer's computer reaches the core as
//! that device.
//!
//! The core tells which device a request comes from by the source address of its connection alone,
//! as on a real appliance, where it is the address the device leased. On one computer every browser
//! calls from `127.0.0.1`. So the simulator leases its devices addresses on the computer's loopback
//! (see `World::lease`), and for a device it opens a port on `127.0.0.1` that carries each
//! connection on to the core's HTTPS port from the device's own address, as the network between a
//! device and the appliance would. It copies the bytes both ways and reads none of them: TLS runs
//! between the browser and the core, with the core's own certificate, and nothing is added for the
//! core to read. A socket can be bound to any address of `127.0.0.0/8` on Linux, so no setup and no
//! privileges are needed.

use std::net::{Ipv4Addr, SocketAddr};

use tokio::net::{TcpListener, TcpSocket, TcpStream};

/// Opens a port on `127.0.0.1` that the system picks, and carries every connection to it on to the
/// core at `core`, from `device`'s address. Answers the port; it stays open for as long as the
/// simulator runs.
pub async fn open(device: Ipv4Addr, core: SocketAddr) -> std::io::Result<u16> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let port = listener.local_addr()?.port();
    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((browser, _)) => {
                    tokio::spawn(carry(browser, device, core));
                }
                Err(e) => eprintln!("the browser of {device} can't connect: {e}"),
            }
        }
    });
    Ok(port)
}

/// One connection from a browser, carried on to the core from `device`'s address until either end
/// closes it.
async fn carry(mut browser: TcpStream, device: Ipv4Addr, core: SocketAddr) {
    let connected = async {
        let socket = TcpSocket::new_v4()?;
        socket.bind(SocketAddr::from((device, 0)))?;
        socket.connect(core).await
    };
    match connected.await {
        Ok(mut to_core) => {
            let _ = tokio::io::copy_bidirectional(&mut browser, &mut to_core).await;
        }
        Err(e) => eprintln!("the browser of {device} can't reach the core at {core}: {e}"),
    }
}
