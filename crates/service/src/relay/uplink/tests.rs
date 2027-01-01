use super::*;
use crate::relay::{SiteIdentity, SiteLink};
use netgo_network::relay::{Reader, write};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UdpSocket,
};

#[tokio::test]
async fn paired_site_forwards_only_fixed_services_and_recovers() {
    timeout(Duration::from_secs(12), exercise())
        .await
        .expect("uplink timed out")
        .unwrap();
}

async fn exercise() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let control = TcpListener::bind("127.0.0.1:0").await?;
    let gateway = UdpSocket::bind("127.0.0.1:0").await?;
    let relay = listener.local_addr()?;
    let site = SiteIdentity::generate()?;
    let config = RelayConfig {
        listen: relay,
        stun: relay,
        certificate: Default::default(),
        key: Default::default(),
        site_id: "test".into(),
        site_key: String::new(),
        client_certificate: site.certificate.clone(),
    };
    let pair =
        rcgen::generate_simple_self_signed(vec![relay.ip().to_string()]).map_err(transport)?;
    let tls = acceptor(
        &config,
        vec![pair.cert.der().clone()],
        PrivateKeyDer::Pkcs8(pair.signing_key.serialize_der().into()),
    )?;
    let link = Link::default();
    let mut state = link.0.subscribe();
    let mut workers = JoinSet::new();
    let server = link.clone();
    workers.spawn(async move { server.serve(listener, tls).await });
    let site_link = |identity: &SiteIdentity| -> Result<SiteLink> {
        Ok(SiteLink {
            relay,
            control: control.local_addr()?,
            gateway: gateway.local_addr()?,
            connector: identity.connector(&pair.cert.pem())?,
        })
    };
    for round in 0..2 {
        let client = site_link(&site)?;
        let connection = workers.spawn(async move { client.session(|_| {}).await });
        state.wait_for(Option::is_some).await.unwrap();
        if round == 0 {
            let unpaired = site_link(&SiteIdentity::generate()?)?;
            assert!(unpaired.session(|_| {}).await.is_err());
            assert!(link.open("other.netgo:443").await.is_err());
        }
        tokio::try_join!(
            exchange_control(&link, &control),
            exchange_packets(&link, &gateway)
        )?;
        connection.abort();
        state.wait_for(Option::is_none).await.unwrap();
        assert!(link.open(CONTROL).await.is_err());
    }
    workers.shutdown().await;
    Ok(())
}

async fn exchange_control(link: &Link, listener: &TcpListener) -> Result<()> {
    let mut client = link.open(CONTROL).await?;
    let (mut origin, _) = listener.accept().await?;
    let data = vec![0x5a; 320 * 1024 + 1];
    let mut reply = vec![0; data.len()];
    let mut buffer = [0; 4096];
    let reflect = async {
        let mut count = 0;
        while count < data.len() {
            let n = origin.read(&mut buffer).await?;
            assert_ne!(n, 0);
            origin.write_all(&buffer[..n]).await?;
            count += n;
        }
        std::io::Result::Ok(())
    };
    let (mut reader, mut writer) = tokio::io::split(&mut client);
    tokio::try_join!(
        writer.write_all(&data),
        reader.read_exact(&mut reply),
        reflect
    )?;
    assert_eq!(data, reply);
    Ok(())
}

async fn exchange_packets(link: &Link, gateway: &UdpSocket) -> Result<()> {
    let mut stream = link.open(WIREGUARD).await?;
    let mut reader = Reader::default();
    let mut packet = vec![0; 32 * 1024];
    for value in 1..=3 {
        let bytes = vec![value; 30 * 1024 + usize::from(value)];
        write(&mut stream, 1, &bytes).await?;
        let (n, peer) = gateway.recv_from(&mut packet).await?;
        assert_eq!(bytes, packet[..n]);
        gateway.send_to(&packet[..n], peer).await?;
        assert_eq!(reader.read(&mut stream).await?, (1, &bytes[..]));
    }
    stream.write_all(&[1, 0, 1, 0, 1]).await?;
    assert!(reader.read(&mut stream).await.is_err());
    Ok(())
}
