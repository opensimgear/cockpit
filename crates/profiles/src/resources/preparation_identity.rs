use super::*;

impl PortPreparation {
    /// Compare a held delivery capability with the exact native observation
    /// captured by this preparation. The caller must independently validate the
    /// token; a prospective companion's resolved route grants no delivery.
    pub fn matches_delivery_identity(&self, token: &ResourceToken, route: &Route) -> bool {
        token.inventory_session == self.pin.inventory_session
            && token.resource_id == self.pin.resource_id
            && token.generation == self.pin.generation
            && token.capability_revision == self.pin.capability_revision
            && token.provider_session == self.pin.provider_session
            && token.route_id == self.pin.route.id
            && token.provider_generation == self.pin.route.provider_generation
            && token.port_id == self.pin.port_id
            && token.contract_hash == self.pin.contract_hash
            && token.access == self.pin.access
            && route == &self.pin.route
    }
}
