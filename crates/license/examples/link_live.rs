//! Manual check of the QR link against the real relay: prints a link and waits for a phone.
//! Nothing received is printed beyond which parts arrived, and nothing is stored.
//!
//!     cargo run -p license --example link_live

#[tokio::main]
async fn main() {
    let http = reqwest::Client::builder().http1_only().build().expect("http client");
    let code = license::link::Code::generate();
    println!("{}", code.link());
    let end = license::relay::wait(&http, license::relay::BASE, &code, "Aura PC (prueba)", || {
        println!("waiting")
    })
    .await;
    match end {
        license::relay::End::Received(s) => println!(
            "received from {}: session {}, license {}, email {}",
            s.from,
            !s.cookie.is_empty(),
            !s.license_key.is_empty(),
            !s.license_email.is_empty()
        ),
        other => println!("{other:?}"),
    }
}
