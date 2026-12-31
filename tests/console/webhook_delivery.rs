use app::models::{Webhook, WebhookDelivery};
use app::support::ledger::{self, Entry};
use app::support::webhooks;
use laravel::testing::prelude::*;
use laravel::{db, queue};
use tokio::io::{self, AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[laravel::test]
async fn webhooks_enabled_outside_this_process_receive_deliveries(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let webhook = Webhook::factory()
        .state(|webhook, _| webhook.enabled(false).events(json!(["record.created"])))
        .create()
        .await?;
    ledger::record(Entry::new("record.created")).await?;
    assert_eq!(WebhookDelivery::query().count().await?, 0);

    // A raw write skips the ledger event, as a change made by another process would...
    let id = webhook.id;
    db::query!("UPDATE _webhooks SET enabled = true WHERE id = {id}")
        .statement()
        .await?;
    ledger::record(Entry::new("record.created")).await?;

    assert_eq!(WebhookDelivery::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn redirects_fail_the_attempt_without_being_followed(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/hook", listener.local_addr()?);

    let webhook = Webhook::factory()
        .state(move |webhook, _| webhook.url(url.clone()))
        .create()
        .await?;
    let delivery = WebhookDelivery::factory()
        .state(move |delivery, _| delivery.webhook_id(webhook.id))
        .create()
        .await?;

    let mut requests = Vec::new();
    tokio::select! {
        delivered = webhooks::deliver(delivery.id) => delivered?,
        served = serve_redirect(&listener, &mut requests) => served?,
    }

    let delivery = WebhookDelivery::find_or_fail(delivery.id).await?;
    assert_ne!(delivery.status, "succeeded");
    assert_eq!(delivery.last_status_code, Some(302));
    assert_eq!(delivery.last_error.as_deref(), Some("webhook responded with HTTP 302"));
    assert_eq!(requests, ["POST /hook HTTP/1.1"]);

    Ok(())
}

#[laravel::test]
async fn ipv4_mapped_ipv6_addresses_follow_ipv4_rules(_app: Application) {
    for host in ["::ffff:10.0.0.1", "::ffff:169.254.169.254", "::ffff:127.0.0.1"] {
        let url = format!("https://[{host}]/hook");
        assert!(webhooks::validate_url(&url).is_err(), "{url} should be refused");
    }

    assert!(webhooks::validate_url("https://[::ffff:8.8.8.8]/hook").is_ok());
}

async fn serve_redirect(listener: &TcpListener, requests: &mut Vec<String>) -> io::Result<()> {
    loop {
        let (mut socket, _) = listener.accept().await?;
        let request = read_request(&mut socket).await?;
        let line = request.lines().next().unwrap_or_default().to_owned();
        let response = if line.contains(" /hook ") {
            "HTTP/1.1 302 Found\r\nLocation: /elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        } else {
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        };
        requests.push(line);
        socket.write_all(response.as_bytes()).await?;
    }
}

async fn read_request(socket: &mut TcpStream) -> io::Result<String> {
    let mut received = Vec::new();
    let mut buffer = [0; 4096];

    loop {
        let read = socket.read(&mut buffer).await?;
        received.extend_from_slice(&buffer[..read]);
        let request = String::from_utf8_lossy(&received).into_owned();

        if read == 0 {
            return Ok(request);
        }
        if let Some((head, body)) = request.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length: ")?.parse().ok())
                .unwrap_or(0);
            if body.len() >= length {
                return Ok(request);
            }
        }
    }
}
