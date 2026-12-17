use super::*;

#[test]
fn members_spread_over_a_team_s_goals_by_weight() {
    let mut g = AiGoals::default();
    let dm = g.add(1, GoalKind::Deathmatch, 50.0, None).unwrap();
    let def = g
        .add(1, GoalKind::Defend, 50.0, Some(GoalTarget::Post(3)))
        .unwrap();
    assert_eq!(g.add(1, GoalKind::Defend, 10.0, None), None);
    assert_eq!(g.add(1, GoalKind::Deathmatch, 0.0, None), None);
    g.member = vec![None; 4];
    for i in 0..4 {
        g.member[i] = g.pick(1).map(|id| (id, 0));
    }
    let ids: Vec<u32> = g.member.iter().map(|m| m.unwrap().0).collect();
    assert_eq!(ids, vec![dm, def, dm, def]);
    g.delete(dm);
    assert_eq!(g.member.iter().filter(|m| m.is_none()).count(), 2);
    assert_eq!(g.pick(1), Some(def));
    g.clear(1);
    assert!(g.member.iter().all(Option::is_none));
    assert_eq!(g.pick(1), None);
}

#[test]
fn the_list_holds_twenty_goals() {
    let mut g = AiGoals::default();
    for _ in 0..SLOTS {
        assert!(g.add(0, GoalKind::Deathmatch, 1.0, None).is_some());
    }
    assert_eq!(g.add(0, GoalKind::Deathmatch, 1.0, None), None);
}
