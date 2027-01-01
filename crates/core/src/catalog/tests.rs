// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

fn with_panel(roles: &[u64]) -> Catalog {
    let mut catalog = Catalog::default();
    let id = catalog.add(Look::Buttons, 200, "Elegí".into(), roles.to_vec());
    assert_eq!(id, Ok(1));
    catalog
}

fn give(replace: &[u64]) -> Result<Choice, Obstacle> {
    Ok(Choice::Give {
        replace: replace.to_vec(),
    })
}

#[test]
fn a_choice_follows_the_roles_the_person_has_now() {
    let mut catalog = with_panel(&[10, 11, 12, 13]);
    catalog.group(vec![10, 11]).unwrap();
    catalog.require(12, 13).unwrap();
    catalog.limit(1, Some(2)).unwrap();
    let choose = |role, held: &[u64]| catalog.choose(catalog.panel(1), role, held);
    assert_eq!(choose(10, &[]), give(&[]));
    assert_eq!(choose(10, &[10]), Ok(Choice::Drop));
    assert_eq!(choose(12, &[10]), Err(Obstacle::Needs(13)));
    assert_eq!(choose(12, &[13]), give(&[]));
    assert_eq!(choose(10, &[12, 13]), Err(Obstacle::Limit(2)));
    // Un reemplazo no cuenta dos veces.
    assert_eq!(choose(10, &[11, 13]), give(&[11]));
    // Los roles de otros lugares no ocupan el máximo del panel.
    assert_eq!(choose(10, &[13, 99, 98]), give(&[]));
    assert_eq!(catalog.choose(None, 10, &[12, 13]), give(&[]));
}

#[test]
fn incompatible_roles_apply_across_panels() {
    let mut catalog = with_panel(&[10]);
    let other = catalog.add(Look::Menu, 201, "Otro".into(), vec![11]);
    assert_eq!(other, Ok(2));
    catalog.group(vec![10, 11]).unwrap();
    assert_eq!(catalog.choose(catalog.panel(2), 11, &[10]), give(&[10]));
    assert_eq!(catalog.ungroup(11), Some(vec![10, 11]));
    assert_eq!(catalog.choose(catalog.panel(2), 11, &[10]), give(&[]));
}

#[test]
fn cycles_contradictions_and_impossible_limits_change_nothing() {
    let mut catalog = with_panel(&[10, 11, 12]);
    catalog.require(10, 11).unwrap();
    catalog.require(11, 12).unwrap();
    let before = catalog.clone();
    assert_eq!(catalog.require(12, 10), Err(Error::Cycle(10)));
    assert_eq!(catalog.require(12, 12), Err(Error::Cycle(10)));
    assert_eq!(catalog.group(vec![10, 11]), Err(Error::Contradiction(10)));
    // También si la incompatibilidad está más atrás en lo que se pide.
    assert_eq!(catalog.group(vec![10, 12]), Err(Error::Contradiction(10)));
    let unreachable = Error::Unreachable { panel: 1, role: 10 };
    assert_eq!(catalog.limit(1, Some(2)), Err(unreachable));
    assert_eq!(catalog.group(vec![10]), Err(Error::Invalid));
    assert_eq!(catalog.group(vec![10, 10]), Err(Error::Invalid));
    assert_eq!(catalog.limit(9, None), Err(Error::Unknown));
    assert_eq!(catalog, before);

    catalog.free(10);
    catalog.group(vec![10, 11]).unwrap();
    assert_eq!(catalog.group(vec![12, 11]), Err(Error::Grouped(11)));
    assert_eq!(catalog.require(10, 11), Err(Error::Contradiction(10)));
    // Un máximo ya puesto también limita una regla posterior.
    catalog.limit(1, Some(1)).unwrap_err();
    catalog.free(11);
    catalog.limit(1, Some(1)).unwrap();
    assert!(matches!(
        catalog.require(12, 11),
        Err(Error::Unreachable { .. })
    ));
}

#[test]
fn an_edit_gets_a_new_version_and_can_be_undone() {
    let mut catalog = with_panel(&[10, 11]);
    assert!(catalog.published(1, 500) && !catalog.published(1, 500));
    let old = catalog.panel(1).unwrap().clone();
    let version = catalog.redraw(1, None, Some(vec![12])).unwrap();
    assert_eq!((version, catalog.panel(1).unwrap().version), (2, 2));
    assert!(!catalog.revert(old.clone(), 1));
    catalog.limit(1, Some(1)).unwrap();
    assert!(catalog.revert(old.clone(), 2));
    let panel = catalog.panel(1).unwrap();
    assert_eq!((&panel.roles, panel.max), (&old.roles, Some(1)));
    assert!(catalog.remove(1).is_some() && catalog.remove(1).is_none());
    // Un número borrado no vuelve a usarse.
    let next = catalog.add(Look::Menu, 200, "x".into(), vec![10]);
    assert_eq!(next, Ok(2));
}

#[test]
fn everything_is_bounded_and_damaged_data_is_rejected() {
    let mut catalog = Catalog::default();
    let add = |catalog: &mut Catalog| catalog.add(Look::Menu, 1, "x".into(), vec![1]);
    for _ in 0..MAX_PANELS {
        add(&mut catalog).unwrap();
    }
    assert_eq!(add(&mut catalog), Err(Error::Full));
    for group in 0..MAX_GROUPS as u64 {
        catalog
            .group(vec![100 + group * 2, 101 + group * 2])
            .unwrap();
    }
    assert_eq!(catalog.group(vec![900, 901]), Err(Error::Full));
    let parts = catalog.parts();
    let restore =
        |last, needs| Catalog::restore(last, parts.panels.to_vec(), parts.groups.to_vec(), needs);
    assert_eq!(restore(parts.last, Vec::new()).as_ref(), Ok(&catalog));
    assert!(restore(1, Vec::new()).is_err());
    assert!(restore(parts.last, vec![(1, 2), (2, 1)]).is_err());
    assert!(restore(parts.last, vec![(1, 2), (1, 3)]).is_err());
    let mut panel = parts.panels[0].clone();
    panel.roles = Vec::new();
    assert!(Catalog::restore(1, vec![panel], Vec::new(), Vec::new()).is_err());
}
