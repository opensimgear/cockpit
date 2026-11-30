use super::*;
use crate::resources::{Availability, ResourceType};

/// Required applies to the component, including blocks without a connected port.
/// Keep the plan for inspection, but never admit a run with a mandatory absence.
pub(super) fn mandatory_unavailable(document: &ProfileDocument, snapshot: &CompileSnapshot, diagnostics: &mut Vec<CompileDiagnostic>) -> bool {
    let mut blocked = false;
    for resource in document.resources.iter().filter(|resource| resource.required && resource.kind != ResourceKind::DebugController) {
        let captured = capture::captured(&resource.id, snapshot);
        let available = captured.is_some_and(|captured| {
            captured.summary.availability == Availability::Online
                && matches!((resource.kind, captured.summary.resource_type),
                    (ResourceKind::Device, ResourceType::HostController | ResourceType::OsgModule)
                    | (ResourceKind::Companion, ResourceType::Companion)
                    | (ResourceKind::Game, ResourceType::GameIntegration))
        });
        if available { continue; }
        blocked = true;
        diagnostics.push(CompileDiagnostic {
            code: "mandatoryResourceUnavailable".into(), severity: DiagnosticSeverity::Error,
            message: format!("Mandatory component {} is unavailable. Reconnect it or remove its mandatory requirement before activation.", resource.name),
            location: GraphLocation { resource_id: Some(resource.id.clone()), ..Default::default() },
        });
    }
    blocked
}
