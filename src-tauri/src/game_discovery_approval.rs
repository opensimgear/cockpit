//! Classify the effective discovery plan before any artwork is staged.
use super::*;

pub(super) fn plan(
    saved: &crate::game_installations::Settings,
    review: &discovery_review::Review,
    request: &Value,
) -> Result<(crate::game_installations::Settings, usize, String), String> {
    fields(request, &["scanId", "actions", "expectedRevision", "expectedPlan"])?;
    if let Some(expected) = request.get("expectedRevision") {
        if expected.as_u64() != Some(saved.revision) {
            return Err("The game library changed after discovery was approved. Review and retry.".into());
        }
    }
    let next = discovery_review::apply(saved, review, request).map_err(|error| {
        if request.get("expectedPlan").is_some() {"The effective discovery plan changed after approval. Review and retry.".to_owned()} else {error}
    })?;
    use sha2::{Digest, Sha256};
    let encoded = serde_json::to_vec(&next).map_err(|_| "Could not fingerprint the discovery plan.")?;
    let fingerprint = format!("{:x}", Sha256::digest(encoded));
    if request.get("expectedPlan").is_some_and(|expected| expected.as_str() != Some(fingerprint.as_str())) {
        return Err("The effective discovery plan changed after approval. Review and retry.".into());
    }
    let count=affected(saved,&next);
    Ok((next,count,fingerprint))
}

fn affected(saved: &crate::game_installations::Settings, next: &crate::game_installations::Settings) -> usize {
    affected_installations(saved,next).len()
}

pub(super) fn affected_summaries(saved:&crate::game_installations::Settings,next:&crate::game_installations::Settings)->Vec<String> {
    affected_installations(saved,next).into_iter().take(4).map(|(id,installation_id)| {
        let game=&saved.games[&id];
        let previous=&game.installations[&installation_id];
        let updated=next.games.get(&id);
        let current=updated.and_then(|game|game.installations.get(&installation_id));
        let mut details=vec![];
        match current {
            None=>details.push(format!("remove installation at {}",short(&previous.root))),
            Some(current)=>{
                if !discovery_review::same_path(&previous.root,&current.root) {
                    details.push(format!("replace installation: {} → {}",short(&previous.root),short(&current.root)));
                }
                if let Some(old)=previous.executable.as_ref().filter(|old|current.executable.as_ref().is_none_or(|new|!discovery_review::same_path(old,new))) {
                    details.push(format!("change runtime: {} → {}",short(old),current.executable.as_deref().map(short).unwrap_or_else(||"cleared".into())));
                }
            }
        }
        if game.selected_installation.as_ref()==Some(&installation_id)
            && updated.and_then(|game|game.selected_installation.as_ref())!=Some(&installation_id) {
            let selected=updated.and_then(|game|game.selected_installation.as_ref()).map(|selected| {
                let root=updated.and_then(|game|game.installations.get(selected)).map(|installation|short(&installation.root)).unwrap_or_default();
                format!("{} at {root}",short(selected))
            }).unwrap_or_else(||"cleared".into());
            details.push(format!("selected installation: {} → {selected}",short(&installation_id)));
        }
        format!("{} [{}] {}",short(&game.name),short(&installation_id),details.join(", "))
    }).collect()
}

fn short(value:&str)->String {
    let characters=value.chars().collect::<Vec<_>>();
    if characters.len()<=180 {value.to_owned()}else {
        format!("{}…{}",characters[..89].iter().collect::<String>(),characters[characters.len()-90..].iter().collect::<String>())
    }
}

fn affected_installations(saved:&crate::game_installations::Settings,next:&crate::game_installations::Settings)->std::collections::BTreeSet<(String,String)> {
    let mut changed = std::collections::BTreeSet::new();
    for (id, game) in &saved.games {
        let updated = next.games.get(id);
        for (installation_id, previous) in &game.installations {
            let current = updated.and_then(|game| game.installations.get(installation_id));
            if current.is_none_or(|current| !discovery_review::same_path(&previous.root, &current.root)
                || previous.executable.as_ref().is_some_and(|old| current.executable.as_ref().is_none_or(|new| !discovery_review::same_path(old, new)))) {
                changed.insert((id.clone(), installation_id.clone()));
            }
        }
        if let Some(selected) = &game.selected_installation {
            if updated.and_then(|game| game.selected_installation.as_ref()) != Some(selected) {
                changed.insert((id.clone(), selected.clone()));
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_installations::{GameRecord,Installation,Settings};

    #[test]
    fn fingerprint_pins_the_effective_plan_when_replacement_counts_match() {
        let directory=crate::test_directory();
        let first=directory.path().join("First.exe");
        let second=directory.path().join("Second.exe");
        let third=directory.path().join("Third.exe");
        for path in [&first,&second,&third] {std::fs::write(path,b"fixture").unwrap();}
        let mut candidate=crate::game_library::Candidate {
            id:"disk:fixture".into(),client:"disk".into(),name:"Fixture".into(),
            install_path:directory.path().to_string_lossy().into_owned(),
            executable_candidates:vec![first.to_string_lossy().into_owned()],preferred_executable:Some(first.to_string_lossy().into_owned()),
            game_id:None,kind:"game".into(),app_id:"fixture".into(),launcher:None,artwork:None,
        };
        let empty=Settings::default();
        let initial=discovery_review::Review {scan_id:"initial".into(),status:"ready".into(),
            entries:discovery_review::test_reconcile(&empty,vec![candidate.clone()]),..Default::default()};
        let (saved,count,_)=plan(&empty,&initial,&json!({"command":"game_discovery_apply","scanId":"initial","actions":[]})).unwrap();
        assert_eq!(count,0);
        candidate.executable_candidates.push(second.to_string_lossy().into_owned());
        let pending=discovery_review::Review {scan_id:"replacement".into(),status:"ready".into(),
            entries:discovery_review::test_reconcile(&saved,vec![candidate]),..Default::default()};
        assert_eq!(pending.entries.len(),1);
        let mut request=json!({"command":"game_discovery_apply","scanId":"replacement",
            "actions":[{"id":pending.entries[0].id,"selected":true,"executable":second}]});
        let (_,count,second_plan)=plan(&saved,&pending,&request).unwrap();assert_eq!(count,1);
        request["actions"][0]["executable"]=json!(third);
        let (_,count,third_plan)=plan(&saved,&pending,&request).unwrap();assert_eq!(count,1);
        assert_ne!(second_plan,third_plan,"same counts cannot authorize different replacements");
        request["expectedRevision"]=json!(saved.revision);
        request["expectedPlan"]=json!(second_plan);
        assert!(plan(&saved,&pending,&request).unwrap_err().contains("changed"));
        request["expectedPlan"]=json!(third_plan);
        assert!(plan(&saved,&pending,&request).is_ok());
        std::fs::remove_file(&third).unwrap();
        assert!(plan(&saved,&pending,&request).unwrap_err().contains("changed"),"approved revalidation failures are stale");
        request.as_object_mut().unwrap().remove("expectedPlan");
        assert!(plan(&saved,&pending,&request).unwrap_err().contains("executable"),"initial validation retains its useful error");
    }

    #[test]
    fn effective_diff_protects_existing_roots_and_selections_but_allows_new_ones() {
        let installation=Installation {root:"C:\\Games\\Fixture".into(),executable:Some("C:\\Games\\Fixture\\Game.exe".into()),executables:vec![],sources:vec![]};
        let mut saved=Settings::default();
        saved.games.insert("fixture".into(),GameRecord {name:"Fixture".into(),installations:[("one".into(),installation.clone())].into(),
            selected_installation:Some("one".into()),integration:None,default_background:None});
        let mut next=saved.clone();
        assert_eq!(affected(&saved,&next),0);
        next.games.get_mut("fixture").unwrap().installations.insert("two".into(),installation);
        assert_eq!(affected(&saved,&next),0,"adding a second copy is routine");
        next.games.get_mut("fixture").unwrap().installations.get_mut("one").unwrap().root="C:\\Games\\Moved".into();
        assert_eq!(affected(&saved,&next),1);
        assert_eq!(affected_summaries(&saved,&next),vec!["Fixture [one] replace installation: C:\\Games\\Fixture → C:\\Games\\Moved"]);
        next=saved.clone();
        next.games.get_mut("fixture").unwrap().installations.get_mut("one").unwrap().executable=Some("C:\\Games\\Fixture\\Other.exe".into());
        assert_eq!(affected(&saved,&next),1);
        assert_eq!(affected_summaries(&saved,&next),vec!["Fixture [one] change runtime: C:\\Games\\Fixture\\Game.exe → C:\\Games\\Fixture\\Other.exe"]);
        next.games.get_mut("fixture").unwrap().installations.get_mut("one").unwrap().executable=None;
        assert_eq!(affected(&saved,&next),1);
        saved.games.get_mut("fixture").unwrap().installations.get_mut("one").unwrap().executable=None;
        assert_eq!(affected(&saved,&next),0);
        next.games.get_mut("fixture").unwrap().installations.get_mut("one").unwrap().executable=Some("C:\\Games\\Fixture\\Game.exe".into());
        assert_eq!(affected(&saved,&next),0,"resolving an unselected runtime is routine");
        next.games.get_mut("fixture").unwrap().selected_installation=None;
        assert_eq!(affected(&saved,&next),1);
        assert_eq!(affected_summaries(&saved,&next),vec!["Fixture [one] selected installation: one → cleared"]);
        next.games.clear();
        assert_eq!(affected(&saved,&next),1,"a removed selected installation counts once");
        saved.games.get_mut("fixture").unwrap().selected_installation=None;
        assert_eq!(affected(&saved,&next),1);
        let template=saved.games.remove("fixture").unwrap();
        for (index,name) in ["One","One","Two","Three","Four","Five"].into_iter().enumerate() {
            let mut game=template.clone();game.name=name.into();
            game.installations.get_mut("one").unwrap().root=format!("C:\\Games\\Fixture-{index}");
            saved.games.insert(format!("fixture-{index}"),game);
        }
        assert_eq!(affected(&saved,&next),6);
        assert_eq!(affected_summaries(&saved,&next),vec![
            "One [one] remove installation at C:\\Games\\Fixture-0",
            "One [one] remove installation at C:\\Games\\Fixture-1",
            "Two [one] remove installation at C:\\Games\\Fixture-2",
            "Three [one] remove installation at C:\\Games\\Fixture-3",
        ],"preview covers actual installations in stable order, with four summaries and an exact total");
        assert_eq!(short(&"x".repeat(200)).chars().count(),180);
    }
}
