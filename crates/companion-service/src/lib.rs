pub mod feedback;
pub mod operation;
pub mod render_profile;
pub use feedback::*;
mod hub;
pub mod pairing_code;
pub mod persistence;
mod publication;
pub mod sources;
pub use hub::*;
pub use hub::profile;
pub use publication::*;
pub use sources::*;
#[cfg(test)]
#[path = "hub_display_tests.rs"]
mod hub_display_tests;
#[cfg(test)]
mod hub_tests;

pub fn qrcode_matrix(payload: &str) -> Result<Vec<Vec<bool>>, String> {
    if payload.len() > 4096 {
        return Err("Pairing offer exceeds QR budget.".into());
    }
    let code = qrcode::QrCode::new(payload.as_bytes())
        .map_err(|_| "Pairing offer does not fit a QR code.")?;
    Ok(code
        .to_colors()
        .chunks(code.width())
        .map(|row| {
            row.iter()
                .map(|color| *color == qrcode::Color::Dark)
                .collect()
        })
        .collect())
}

pub mod browser;
pub mod client;
pub mod client_cache;
mod discovery;
pub mod server;
pub mod tls;

#[cfg(test)]
mod transport_tests;

#[cfg(test)]
#[path = "pairing_approval_tests.rs"]
mod pairing_approval_tests;
