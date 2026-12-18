//! Taking a pair over on a real card: what is refused, in what state both queues come back, and
//! what a refused post leaves. Nothing is sent: a connection changes nothing on a port.
//!
//! Where a library, a ConnectX or a RoCE v2 address is absent, each test says so and passes.

mod common;

use common::{Link, Rig};
use devlib::test_util::Watch;
use devlib_ibverbs::abi::{ibv_qp_state, ibv_qp_type};
use devlib_ibverbs::{Cq, Qp};
use devlib_mlx5dv::{
    self as mlx5dv, AttachError, LocalError, MsgLen, PostError, Wqe, mlx5dv_init_obj,
    mlx5dv_is_supported, post,
};
use worldports::{Call, World};
use worldports_host::{Host, observed};

worldports::sites! {
    attached.order: call(devlib_mlx5dv::post),
}

/// Attaches, and expects to be refused: why, and both queues.
fn refused<W: World>(rig: &Rig<W>, qp: Qp<W>, cq: Cq<W>) -> (AttachError, Qp<W>, Cq<W>) {
    mlx5dv::attach(&rig.direct, &rig.verbs, qp, cq)
        .expect_err("refused")
        .into_parts()
}

#[test]
fn a_connected_pair_is_attached_and_goes_before_its_queue_or_after() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(rig) = Rig::open(&w) else { return };
    let Link { near, far, .. } = rig.link(|_| {});
    let (sq, cq) = mlx5dv::attach(&rig.direct, &rig.verbs, near.0, near.1).expect("attaches");
    assert!(sq.room() >= common::DEPTH && sq.room().is_power_of_two());
    assert!(sq.max_inline() >= common::INLINE as usize);
    assert_eq!(sq.max_msg(), MsgLen::new(1 << 30).unwrap());
    drop(sq);
    drop(cq);
    let (sq, cq) = mlx5dv::attach(&rig.direct, &rig.verbs, far.0, far.1).expect("attaches");
    // The pair keeps the queue: its count goes with it.
    drop(cq);
    drop(sq);
    let count = |entry: &str| watch.of(&format!("ibverbs.{entry}"));
    assert_eq!(count("ibv_destroy_qp").succeeded, 2);
    assert_eq!(count("ibv_destroy_cq").succeeded, 3);
}

#[test]
fn a_pair_that_cannot_be_driven_comes_back_with_its_queue_and_the_reason() {
    let Some(rig) = Rig::open(&Host) else { return };
    let (sends, receives) = (rig.cq(1023, None), rig.cq(64, None));
    let qp = rig.qp(rig.spec(&sends, &receives));

    let (why, qp, sends) = refused(&rig, qp, sends);
    assert!(
        matches!(why, AttachError::NotReady(ibv_qp_state::RESET)),
        "{why}"
    );
    let (why, qp, receives) = refused(&rig, qp, receives);
    assert!(matches!(why, AttachError::NotSendCq), "{why}");
    let other = sends.clone();
    let (why, qp, sends) = refused(&rig, qp, sends);
    assert!(matches!(why, AttachError::SharedCq), "another count: {why}");
    drop(other);

    let mut spec = rig.spec(&sends, &receives);
    spec.qp_type = ibv_qp_type::UD;
    let ud = rig.qp(spec);
    let (why, ud, sends) = refused(&rig, ud, sends);
    assert!(
        matches!(why, AttachError::NotConnection(ibv_qp_type::UD)),
        "{why}"
    );
    drop(ud);

    let both = rig.cq(1023, None);
    let one = rig.qp(rig.spec(&both, &both));
    let (why, one, both) = refused(&rig, one, both);
    assert!(matches!(why, AttachError::SharedCq), "its receives': {why}");
    drop((one, both));

    // After all that the pair is as it was: connected, it attaches.
    rig.connect(&qp, &qp);
    mlx5dv::attach(&rig.direct, &rig.verbs, qp, sends).expect("attaches");
}

#[test]
fn a_refused_call_of_the_librarys_is_named_and_the_pair_attaches_afterwards() {
    let watch = Watch::family("mlx5dv");
    let w = observed! { observer: watch.clone() };
    let Some(rig) = Rig::open(&w) else { return };
    let Link { near, .. } = rig.link(|_| {});
    let (mut qp, mut cq) = near;
    // The pair's question, then the completion queue's.
    for asked in [0, 1] {
        watch.reset();
        watch.refuse_after(mlx5dv_init_obj::ENTRY, "EOPNOTSUPP", asked);
        let why;
        (why, qp, cq) = refused(&rig, qp, cq);
        let AttachError::Os { entry, source } = why else {
            panic!("{why}")
        };
        assert_eq!(entry, mlx5dv_init_obj::ENTRY);
        assert_eq!(source.raw_os_error(), Some(libc::EOPNOTSUPP));
    }
    watch.reset();
    mlx5dv::attach(&rig.direct, &rig.verbs, qp, cq).expect("attaches");
    let told: Vec<_> = watch.order().into_iter().map(|(entry, _)| entry).collect();
    let expected = [
        mlx5dv_is_supported::ENTRY,
        mlx5dv_init_obj::ENTRY,
        mlx5dv_init_obj::ENTRY,
    ];
    assert_eq!(told, expected, "and nothing when it is dropped");
}

#[test]
fn a_post_that_is_refused_writes_nothing_and_reaches_the_world_only_when_it_is_the_queues() {
    let watch = Watch::family("mlx5dv");
    let w = observed! { observer: watch.clone() };
    let Some(rig) = Rig::open(&w) else { return };
    let Link { near, .. } = rig.link(|_| {});
    let (mut sq, _cq) = mlx5dv::attach(&rig.direct, &rig.verbs, near.0, near.1).expect("attaches");
    let room = sq.room();
    let region = sq.region(&rig.mr).expect("the same domain");

    let long = vec![0; sq.max_inline() + 1];
    // SAFETY: (each) the request copies its bytes or is refused; nothing posts through verbs.
    let posted = unsafe { sq.post(&Wqe::send_inline(&long)) };
    let max = sq.max_inline();
    assert_eq!(posted, Err(PostError::InlineTooLong { len: max + 1, max }));
    let four = MsgLen::new(4).unwrap();
    let remote = mlx5dv::Remote { iova: 0, rkey: 0 };
    let atomic = Wqe::atomic_fa(region.local(0, four).unwrap(), remote, 1);
    // SAFETY: as above.
    let posted = unsafe { sq.post(&atomic) };
    assert_eq!(posted, Err(PostError::AtomicLength(four)));
    assert_eq!(
        watch.of(post::ENTRY).entered,
        0,
        "a request no card would take"
    );

    watch.refuse_next(post::ENTRY, "ENOMEM");
    let labelled = sq.at(sites::ORDER);
    // SAFETY: as above.
    let posted = unsafe { labelled.post(&Wqe::send_empty()) };
    assert_eq!(posted, Err(PostError::Full));
    assert_eq!(watch.of(post::ENTRY).refused, 1);
    assert_eq!(sq.room(), room);
}

#[test]
fn memory_of_another_domain_is_no_region_of_the_queues() {
    let Some(rig) = Rig::open(&Host) else { return };
    let Some(other) = Rig::open(&Host) else {
        return;
    };
    let Link { near, .. } = rig.link(|_| {});
    let (sq, _cq) = mlx5dv::attach(&rig.direct, &rig.verbs, near.0, near.1).expect("attaches");
    assert_eq!(sq.region(&other.mr).unwrap_err(), LocalError::OtherDomain);
    let own = sq.region(&rig.mr).expect("the same domain");
    assert_eq!((own.iova(), own.lkey()), (rig.mr.iova(), rig.mr.lkey()));
    assert_eq!(own.len(), rig.mr.len());
}
