use feed::derive::live::Overview;

use super::*;

#[test]
fn a_refused_reply_stays_with_its_session_until_dismissed() {
    let mut s = crate::empty(Overview::default(), false);
    s.notify.refused.push(("old".into(), "first words".into()));
    s.notify.refused.push(("other".into(), "elsewhere".into()));
    s.notify.refused.push(("old".into(), "second words".into()));
    s.rekeyed.insert("old".into(), "new".into());
    assert_eq!(refused(&s, "new"), vec![(0, "first words".to_string()), (2, "second words".to_string())]);
    assert!(refused(&s, "old").is_empty());
    forget_refused(&mut s, 0);
    assert_eq!(refused(&s, "new"), vec![(1, "second words".to_string())]);
    forget_refused(&mut s, 9);
    assert_eq!(s.notify.refused.len(), 2);
}
