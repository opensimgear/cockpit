use super::*;

pub(super) fn hardware_pin(
    before_token: Option<&ResourceToken>,
    before_route: Option<&osg_profiles::resources::Route>,
    after_pin: Option<&PortPreparation>,
    after_route: Option<&osg_profiles::resources::Route>,
    validate: impl Fn(&ResourceToken) -> Result<(), String>,
) -> Result<(), String> {
    let Some(token) = before_token else {
        if before_route != after_route {
            return Err("An acquired hardware route changed while the game was starting.".into());
        }
        if before_route.is_some() {
            return Err("The held hardware has no actual delivery capability.".into());
        }
        return Ok(());
    };
    validate(token)?;
    let pin = after_pin.ok_or("The launched profile lost an acquired hardware preparation.")?;
    // Companion preparation clears readiness on its prospective resolved route.
    // Compare the held authority with the captured observation instead, while
    // still requiring the compiled route to match that preparation exactly.
    if after_route != Some(&pin.resolved().route) {
        return Err("An acquired hardware route changed while the game was starting.".into());
    }
    if !before_route.is_some_and(|route| pin.matches_delivery_identity(token, route)) {
        return Err(
            "The hardware identity, capabilities or provider changed during game startup.".into(),
        );
    }
    Ok(())
}
