#![cfg_attr(
    feature = "unstable-provider-api",
    feature(error_generic_member_access)
)]

//! Constructing a typed failure is independent of reporting it.
use snafu::{ErrorCompat, IntoError, OptionExt, ResultExt, Snafu};
use std::{error::Error, fmt};

struct Raw<'a>(&'a str); // Intentionally no Debug, Display, or Error.

#[derive(Debug, Snafu)]
enum ReadFailure<E> {
    #[snafu(display("read failed after {completed} bytes"))]
    Host { source: E, completed: usize },
    #[snafu(display("unexpected EOF after {completed} bytes"))]
    Eof { completed: usize },
}

fn attach<T, E>(result: Result<T, E>) -> Result<T, ReadFailure<E>> {
    result.context(HostSnafu { completed: 3usize })
}

#[test]
fn arbitrary_borrowed_source_can_be_constructed_and_displayed() {
    let text = String::from("borrowed failure");
    let error = attach::<(), _>(Err(Raw(&text))).err().unwrap();
    assert_eq!(error.to_string(), "read failed after 3 bytes");
    assert!(ErrorCompat::backtrace(&error).is_none());
    match error {
        ReadFailure::Host {
            source: Raw(s),
            completed,
        } => {
            assert_eq!(s, text);
            assert_eq!(completed, 3);
        }
        _ => panic!("wrong variant"),
    }
    let error: ReadFailure<Raw<'_>> = EofSnafu { completed: 2usize }.build();
    assert_eq!(error.to_string(), "unexpected EOF after 2 bytes");
    let error: Result<(), ReadFailure<Raw<'_>>> = None.context(EofSnafu { completed: 0usize });
    assert!(matches!(error, Err(ReadFailure::Eof { completed: 0 })));
    let error = Err::<(), _>(Raw(&text)).with_context(|_| HostSnafu { completed: 4usize });
    assert!(matches!(error, Err(ReadFailure::Host { completed: 4, .. })));
    let error: Result<(), ReadFailure<Raw<'_>>> =
        None.with_context(|| EofSnafu { completed: 1usize });
    assert!(error.is_err());
}

#[test]
fn standard_sources_keep_the_source_chain() {
    let error = attach::<(), _>(Err(std::io::Error::other("device failed")))
        .err()
        .unwrap();
    assert!(error.source().unwrap().is::<std::io::Error>());
    let outer = attach::<(), _>(Err(error)).err().unwrap();
    assert!(outer
        .source()
        .unwrap()
        .source()
        .unwrap()
        .is::<std::io::Error>());
    assert_eq!(ErrorCompat::iter_chain(&outer).count(), 3);
}

#[derive(Debug, Snafu)]
#[snafu(display("{value} {value:#?} {hex:#x}"))]
struct Values<T, H> {
    value: T,
    hex: H,
}

#[test]
fn formatting_bounds_do_not_restrict_construction() {
    let _value: Values<Raw<'_>, Raw<'_>> = ValuesSnafu {
        value: Raw("a"),
        hex: Raw("b"),
    }
    .build();
    let value = ValuesSnafu {
        value: "label",
        hex: 15u8,
    }
    .build::<&str, u8>();
    assert_eq!(value.to_string(), "label \"label\" 0xf");
    fn assert_error<E: Error>(_: &E) {}
    assert_error(&value);
}

trait Describe {
    type Description;
    fn describe(&self) -> Self::Description;
}
struct Described;
impl Describe for Described {
    type Description = &'static str;
    fn describe(&self) -> &'static str {
        "description"
    }
}

#[derive(Debug, Snafu)]
#[snafu(display("{}", value.describe()), display_bounds(T: Describe, T::Description: fmt::Display))]
struct Description<T> {
    value: T,
}

#[derive(Debug, Snafu)]
#[snafu(display(concat!("constant", " message")), display_bounds())]
struct ExplicitEmpty<T> {
    value: T,
}

#[test]
fn explicit_bounds_replace_inference_including_an_empty_list() {
    let error: Description<Described> = DescriptionSnafu { value: Described }.build();
    assert_eq!(error.to_string(), "description");
    let _: Description<Raw<'_>> = DescriptionSnafu { value: Raw("raw") }.build();
    let error: ExplicitEmpty<Raw<'_>> = ExplicitEmptySnafu { value: Raw("raw") }.build();
    assert_eq!(error.to_string(), "constant message");
}

#[derive(Debug, Snafu)]
#[snafu(display_bounds(T: fmt::Display))]
enum EnumDisplay<T> {
    #[snafu(display("{value}"))]
    Value { value: T },
    #[snafu(display("empty"))]
    Empty,
}

#[test]
fn enum_bounds_apply_to_the_whole_display_impl() {
    let e = ValueSnafu { value: "value" }.build::<&str>();
    assert_eq!(e.to_string(), "value");
    let _: EnumDisplay<Raw<'_>> = EmptySnafu.build();
}

trait Host {
    type Failure;
}
struct Device;
impl Host for Device {
    type Failure = std::io::Error;
}

#[derive(Snafu)]
#[snafu(display("host failed"))]
struct Associated<H: Host> {
    source: H::Failure,
}
// Standard derive(Debug) would add H: Debug, unrelated to the source's type.
impl<H: Host> fmt::Debug for Associated<H>
where
    H::Failure: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Associated").field(&self.source).finish()
    }
}

#[derive(Debug, Snafu)]
#[snafu(display("boxed source"))]
struct Boxed<E: ?Sized> {
    source: Box<E>,
}

#[test]
fn associated_and_boxed_dyn_sources_remain_supported() {
    let e: Associated<Device> = AssociatedSnafu.into_error(std::io::Error::other("io"));
    assert!(e.source().unwrap().is::<std::io::Error>());
    let e: Boxed<dyn Error> =
        BoxedSnafu.into_error(Box::new(std::io::Error::other("io")) as Box<dyn Error>);
    assert!(e.source().unwrap().is::<std::io::Error>());
}

#[derive(Debug, Snafu)]
#[snafu(transparent)]
struct Transparent<E> {
    source: E,
}

#[derive(Debug, Snafu)]
#[snafu(source(from(exact)))]
struct Opaque<E>(E);

#[derive(Debug, Snafu)]
#[snafu(display("converted"))]
struct Converted<E> {
    #[snafu(source(from(E, Box::new)))]
    source: Box<E>,
}

#[test]
fn transparent_opaque_and_transformed_construction_is_unconstrained() {
    let _: Transparent<Raw<'_>> = Raw("a").into();
    let _: Opaque<Raw<'_>> = Raw("a").into();
    let e: Converted<Raw<'_>> = ConvertedSnafu.into_error(Raw("a"));
    assert_eq!(e.source.0, "a");
    let e: Converted<std::io::Error> = ConvertedSnafu.into_error(std::io::Error::other("io"));
    assert!(e.source().unwrap().is::<std::io::Error>());
    let inner = attach::<(), _>(Err(std::io::Error::other("io")))
        .err()
        .unwrap();
    let e: Transparent<_> = inner.into();
    assert!(e.source().unwrap().is::<std::io::Error>());
    let e: Opaque<_> = attach::<(), _>(Err(std::io::Error::other("io")))
        .err()
        .unwrap()
        .into();
    assert!(e.source().unwrap().is::<std::io::Error>());
}

struct OnlyCompat;
impl ErrorCompat for OnlyCompat {}
#[derive(Debug, Snafu)]
#[snafu(display("delegated"))]
struct Delegated<E> {
    #[snafu(backtrace)]
    source: E,
}
#[test]
fn backtrace_compatibility_is_independent_of_error() {
    let e: Delegated<OnlyCompat> = DelegatedSnafu.into_error(OnlyCompat);
    assert!(ErrorCompat::backtrace(&e).is_none());
    let _: Delegated<Raw<'_>> = DelegatedSnafu.into_error(Raw("raw"));
}

#[derive(Debug, Snafu)]
#[snafu(display("{{{1:.*}}} {value:x?} {value:#X?}", precision, value))]
struct FormatCursor<T> {
    value: T,
    precision: usize,
}
#[derive(Debug, Snafu)]
#[snafu(display("{value:width$.precision$}", width = width, precision = precision))]
struct DynamicWidth<T> {
    value: T,
    width: usize,
    precision: usize,
}
#[derive(Debug, Snafu)]
#[snafu(display("{value:0$}", width))]
struct WidthZero<T> {
    value: T,
    width: usize,
}
#[derive(Debug, Snafu)]
#[snafu(display("{value:p}"))]
struct Pointer<T> {
    value: T,
}

#[test]
fn format_parameter_mapping_and_borrowed_pointer_semantics() {
    let e: FormatCursor<f64> = FormatCursorSnafu {
        value: 1.2345,
        precision: 2usize,
    }
    .build();
    assert_eq!(e.to_string(), "{1.23} 1.2345 1.2345");
    let e: DynamicWidth<f64> = DynamicWidthSnafu {
        value: 1.2345,
        width: 6usize,
        precision: 2usize,
    }
    .build();
    assert_eq!(e.to_string(), "  1.23");
    let e: WidthZero<&str> = WidthZeroSnafu {
        value: "a",
        width: 3usize,
    }
    .build();
    assert_eq!(e.to_string(), "a  ");
    let e: Pointer<Raw<'_>> = PointerSnafu { value: Raw("raw") }.build();
    assert!(e.to_string().starts_with("0x"));
}

#[test]
fn construction_protocol_does_not_require_error_compat() {
    struct Unreported<E>(E);
    struct Context;
    impl<E> IntoError<Unreported<E>> for Context {
        type Source = E;
        fn into_error(self, source: E) -> Unreported<E> {
            Unreported(source)
        }
    }
    let error = Err::<(), _>(Raw("raw")).context(Context).err().unwrap();
    assert_eq!(error.0 .0, "raw");
}

#[derive(Debug)]
struct BorrowedError<'a>(&'a str);
impl fmt::Display for BorrowedError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl Error for BorrowedError<'_> {}

#[test]
fn non_static_error_is_a_valid_payload() {
    let text = String::from("borrowed error");
    let error = attach::<(), _>(Err(BorrowedError(&text))).err().unwrap();
    assert_eq!(error.to_string(), "read failed after 3 bytes");
    assert!(format!("{error:?}").contains("borrowed error"));
}

#[derive(Debug)]
struct SourceMarker;
impl snafu::GenerateImplicitData for SourceMarker {
    fn generate() -> Self {
        panic!("must preserve generate_with_source")
    }
    fn generate_with_source(source: &dyn Error) -> Self {
        assert_eq!(source.to_string(), "original");
        Self
    }
}
#[derive(Debug, Snafu)]
#[snafu(display("implicit context"))]
struct Implicit<E> {
    source: E,
    #[snafu(implicit)]
    marker: SourceMarker,
}
#[test]
fn implicit_data_keeps_source_aware_generation() {
    let error: Implicit<_> = ImplicitSnafu.into_error(std::io::Error::other("original"));
    assert_eq!(error.source().unwrap().to_string(), "original");
}

#[cfg(feature = "futures")]
mod asynchronous {
    use super::*;
    use futures_core::Stream;
    use snafu::futures::{TryFutureExt, TryStreamExt};
    use std::{
        future::{ready, Future},
        pin::Pin,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
    };

    struct Noop;
    impl Wake for Noop {
        fn wake(self: Arc<Self>) {}
    }
    struct Once<'a>(Option<Raw<'a>>);
    impl<'a> Stream for Once<'a> {
        type Item = Result<(), Raw<'a>>;
        fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            Poll::Ready(self.0.take().map(Err))
        }
    }
    #[test]
    fn future_and_stream_context_accept_non_debug_borrowed_sources() {
        let text = String::from("async borrowed");
        let waker = Waker::from(Arc::new(Noop));
        let mut cx = Context::from_waker(&waker);
        let mut future =
            Box::pin(ready(Err::<(), _>(Raw(&text))).context(HostSnafu { completed: 5usize }));
        assert!(matches!(
            future.as_mut().poll(&mut cx),
            Poll::Ready(Err(ReadFailure::Host { completed: 5, .. }))
        ));
        let mut future = Box::pin(
            ready(Err::<(), _>(Raw(&text))).with_context(|_| HostSnafu { completed: 6usize }),
        );
        assert!(matches!(
            future.as_mut().poll(&mut cx),
            Poll::Ready(Err(ReadFailure::Host { completed: 6, .. }))
        ));
        let mut stream = Box::pin(Once(Some(Raw(&text))).context(HostSnafu { completed: 7usize }));
        assert!(matches!(
            stream.as_mut().poll_next(&mut cx),
            Poll::Ready(Some(Err(ReadFailure::Host { completed: 7, .. })))
        ));
        assert!(matches!(
            stream.as_mut().poll_next(&mut cx),
            Poll::Ready(None)
        ));
        let mut stream =
            Box::pin(Once(Some(Raw(&text))).with_context(|_| HostSnafu { completed: 8usize }));
        assert!(matches!(
            stream.as_mut().poll_next(&mut cx),
            Poll::Ready(Some(Err(ReadFailure::Host { completed: 8, .. })))
        ));
    }
}

#[derive(Debug, Snafu)]
#[snafu(display("source: {source:?}; operation: {operation}"))]
struct SourceDisplay<E, O> {
    source: E,
    operation: O,
}

#[derive(Debug)]
struct Constant<T>(T);
impl<T> fmt::Display for Constant<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("constant")
    }
}
#[derive(Debug, Snafu)]
#[snafu(display("{value}"))]
struct WholeField<T> {
    value: Constant<T>,
}

#[test]
fn display_constraints_follow_used_field_types() {
    let e: SourceDisplay<u8, &str> = SourceDisplaySnafu { operation: "read" }.into_error(7);
    assert_eq!(e.to_string(), "source: 7; operation: read");
    let e: WholeField<Raw<'_>> = WholeFieldSnafu {
        value: Constant(Raw("raw")),
    }
    .build();
    assert_eq!(e.to_string(), "constant");
    let label = String::from("borrowed context");
    let e: SourceDisplay<std::io::Error, &str> = SourceDisplaySnafu {
        operation: label.as_str(),
    }
    .into_error(std::io::Error::other("io"));
    // Only the source needs to support 'static error erasure, not the context.
    assert!(e.source().unwrap().is::<std::io::Error>());
}

#[test]
fn reference_formatting_is_independent_of_borrow_lifetimes() {
    #[derive(Debug, Snafu)]
    #[snafu(display("{left} -> {right}"))]
    struct MismatchError<'a, 'b> {
        left: &'a str,
        right: &'b str,
    }

    #[derive(Debug, Snafu)]
    enum SideError<'a, 'b, T> {
        #[snafu(display("{value} {value:?} {value:x}"))]
        Left { value: &'a T },
        #[snafu(display("{value} {value:?} {value:x}"))]
        Right { value: &'b T },
    }

    let text = String::from("new");
    let mismatch = MismatchError {
        left: "old",
        right: &text,
    };
    assert_eq!(mismatch.to_string(), "old -> new");
    assert_eq!(SideError::Left { value: &10 }.to_string(), "10 10 a");
    assert_eq!(SideError::Right { value: &11 }.to_string(), "11 11 b");
}

#[test]
#[allow(non_snake_case)] // The local lifetime deliberately matches the type parameter.
fn qualified_names_and_local_binders_do_not_capture_type_parameters() {
    mod external {
        pub type T = Box<dyn std::error::Error>;
    }

    #[derive(Debug, Snafu)]
    enum ScopedError<T> {
        Wrapped {
            source: external::T,
        },
        #[snafu(display(concat!("local", " names")))]
        Local {
            callback: for<'T> fn(&'T ()),
            array: [u8; {
                type T = u8;
                core::mem::size_of::<T>()
            }],
        },
        Other {
            value: T,
        },
    }

    let error: ScopedError<u8> = WrappedSnafu.into_error(Box::new(std::io::Error::other("io")));
    assert!(error.source().unwrap().is::<std::io::Error>());
    let local = ScopedError::<u8>::Local {
        callback: |_| {},
        array: [0],
    };
    assert_eq!(local.to_string(), "local names");
    let _: ScopedError<u8> = OtherSnafu { value: 1u8 }.build();
}

#[test]
fn projected_sources_keep_each_diagnostic_capability() {
    trait Family {
        type Cause;
    }

    #[derive(Debug, Snafu)]
    #[snafu(display("cause {source}"))]
    struct RecordError<T> {
        #[snafu(backtrace)]
        source: <Self as Family>::Cause,
        data: T,
    }

    impl<T> Family for RecordError<T> {
        type Cause = T;
    }

    #[derive(Debug, Snafu)]
    #[snafu(display("leaf"))]
    struct LeafError;

    let record: RecordError<LeafError> = RecordSnafu { data: LeafError }.into_error(LeafError);
    assert_eq!(record.to_string(), "cause leaf");
    assert!(record.source().unwrap().is::<LeafError>());
    assert!(record.backtrace().is_none());
}

#[test]
fn implicit_fields_use_the_declared_pointee_capability() {
    type Owned<T> = Box<T>;

    #[derive(Debug, Snafu)]
    #[snafu(error_bounds())]
    struct AliasedError<T: ?Sized + snafu::AsErrorSource> {
        source: Owned<T>,
        backtrace: snafu::Backtrace,
        #[snafu(implicit)]
        marker: SourceMarker,
    }

    let source: Box<dyn Error> = Box::new(std::io::Error::other("original"));
    let error: AliasedError<dyn Error> = AliasedSnafu.into_error(source);
    assert!(error.source().unwrap().is::<std::io::Error>());
    assert!(error.backtrace().is_some());
}

#[test]
fn whatever_generates_implicit_fields_before_transforming_the_source() {
    use snafu::FromString;

    #[derive(Debug)]
    struct Saved<E>(E);

    #[derive(Debug, Snafu)]
    #[snafu(display("original"))]
    struct LeafError;

    impl fmt::Display for Saved<LeafError> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("saved")
        }
    }
    impl Error for Saved<LeafError> {}

    #[derive(Debug, Snafu)]
    #[snafu(whatever, display("{message}"))]
    struct MessageError<E> {
        #[snafu(source(from(E, |e| Some(Saved(e)))))]
        source: Option<Saved<E>>,
        message: String,
        #[snafu(implicit)]
        marker: SourceMarker,
    }

    let error = MessageError::with_source(std::io::Error::other("original"), "message".into());
    assert_eq!(error.to_string(), "message");
    assert_eq!(error.source.unwrap().0.to_string(), "original");

    let reportable = MessageError::with_source(LeafError, "message".into());
    let stored = reportable.source().unwrap();
    assert!(stored.is::<Saved<LeafError>>());
    assert_eq!(stored.to_string(), "saved");
}

#[cfg(feature = "unstable-provider-api")]
#[test]
fn generic_providers_follow_the_fields_used_by_provide() {
    use std::error::request_ref;

    #[derive(Debug, Snafu)]
    struct TracedError<B> {
        backtrace: B,
    }

    #[derive(Debug, Snafu)]
    enum DetailsError<T, B> {
        Details {
            #[snafu(provide)]
            data: T,
        },
        Trace {
            backtrace: B,
        },
    }

    let traced: TracedError<snafu::Backtrace> = TracedSnafu.build();
    assert!(request_ref::<snafu::Backtrace>(&traced).is_some());
    let details: DetailsError<u32, snafu::Backtrace> = DetailsSnafu { data: 42u32 }.build();
    assert_eq!(request_ref::<u32>(&details), Some(&42));
    let trace: DetailsError<u32, snafu::Backtrace> = TraceSnafu.build();
    assert!(request_ref::<snafu::Backtrace>(&trace).is_some());
}

#[test]
fn associated_bindings_can_refer_to_self_without_forwarding_display() {
    trait Related: fmt::Debug {
        type Owner;
    }

    #[derive(Debug, Snafu)]
    #[snafu(display("{relation}"))]
    struct RelatedError<T> {
        relation: Box<dyn Related<Owner = Self>>,
        value: T,
    }

    impl<T: fmt::Display> fmt::Display for dyn Related<Owner = RelatedError<T>> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("related")
        }
    }

    #[derive(Debug)]
    struct Relation;
    impl Related for Relation {
        type Owner = RelatedError<u32>;
    }

    let error = RelatedError {
        relation: Box::new(Relation),
        value: 1u32,
    };
    assert_eq!(error.to_string(), "related");
}

#[test]
fn implicit_fields_follow_custom_pointer_deref_with_where_bounds() {
    #[derive(Debug)]
    struct Pointer<'ctx, T: ?Sized>(&'ctx T);
    impl<T: ?Sized> core::ops::Deref for Pointer<'_, T> {
        type Target = T;
        fn deref(&self) -> &T {
            self.0
        }
    }

    #[derive(Debug, Snafu)]
    #[snafu(error_bounds())]
    struct IndirectError<'ctx, T: ?Sized>
    where
        T: snafu::AsErrorSource,
    {
        source: Pointer<'ctx, T>,
        #[snafu(implicit)]
        marker: SourceMarker,
    }

    let original = std::io::Error::other("original");
    let error: IndirectError<'_, dyn Error> = IndirectSnafu.into_error(Pointer(&original));
    assert!(error.source().unwrap().is::<std::io::Error>());
}

#[cfg(feature = "unstable-provider-api")]
#[test]
fn only_enabled_providers_add_bounds_to_error() {
    use std::error::request_ref;

    #[derive(Debug, Snafu)]
    #[snafu(provide(ref, T => data))]
    struct ExplicitError<T, B> {
        data: T,
        #[snafu(provide(false))]
        backtrace: B,
    }

    let error = ExplicitError {
        data: 17u16,
        backtrace: (),
    };
    assert_eq!(request_ref::<u16>(&error), Some(&17));
    assert!(request_ref::<snafu::Backtrace>(&error).is_none());

    #[derive(Debug, Snafu)]
    #[snafu(source(from(exact)), provide(ref, E => v))]
    struct PublicError<E>(E);

    let error = PublicError(std::io::Error::other("io"));
    assert_eq!(
        request_ref::<std::io::Error>(&error).unwrap().to_string(),
        "io"
    );

    #[derive(Debug, Snafu)]
    struct ConvertedError<E> {
        #[snafu(provide, source(from(E, Box::new)))]
        source: Box<E>,
    }

    let error: ConvertedError<_> = ConvertedSnafu.into_error(std::io::Error::other("boxed"));
    assert_eq!(
        request_ref::<std::io::Error>(&error).unwrap().to_string(),
        "boxed"
    );
}

#[test]
fn const_arguments_are_generic_even_without_braces() {
    #[derive(Debug)]
    struct Buffer<const N: usize>([u8; N]);

    impl fmt::Display for Buffer<1> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            self.0[0].fmt(f)
        }
    }

    #[derive(Debug, Snafu)]
    #[snafu(display("{buffer}"))]
    struct BufferError<const N: usize> {
        buffer: Buffer<N>,
    }

    let error: BufferError<1> = BufferSnafu {
        buffer: Buffer([7]),
    }
    .build();
    assert_eq!(error.to_string(), "7");
    let _: BufferError<0> = BufferSnafu { buffer: Buffer([]) }.build();

    macro_rules! id {
        ($n:ident) => {
            $n
        };
    }
    #[derive(Snafu)]
    #[snafu(display("{buffer}"))]
    struct MacroBufferError<const N: usize> {
        buffer: Buffer<{ id!(N) }>,
    }
    assert_eq!(
        MacroBufferError {
            buffer: Buffer([7])
        }
        .to_string(),
        "7"
    );
}

#[test]
fn display_preserves_reference_impls_and_object_lifetimes() {
    #[derive(Debug)]
    struct OnlyRef;
    impl fmt::Display for &OnlyRef {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("by reference")
        }
    }

    #[derive(Debug, Snafu)]
    #[snafu(display("{value}"))]
    struct ReferenceError<'a, T> {
        value: &'a T,
    }
    assert_eq!(
        ReferenceError { value: &OnlyRef }.to_string(),
        "by reference"
    );

    #[derive(Debug, Snafu)]
    #[snafu(display("{left}/{right}"))]
    struct PairError<'a, 'b, T> {
        left: &'a T,
        right: &'b T,
    }
    let pair = PairError {
        left: &OnlyRef,
        right: &OnlyRef,
    };
    assert_eq!(pair.to_string(), "by reference/by reference");

    #[derive(Debug, Snafu)]
    #[snafu(display("{left}/{right}"))]
    struct NestedError<'a, 'b, T> {
        left: &'a &'a T,
        right: &'b &'b T,
    }
    let nested = NestedError {
        left: &&OnlyRef,
        right: &&OnlyRef,
    };
    assert_eq!(nested.to_string(), "by reference/by reference");

    trait Descr<T>: fmt::Debug + fmt::Display {}
    impl Descr<u8> for &str {}

    #[derive(Debug, Snafu)]
    #[snafu(display("{value}"))]
    struct ObjectError<'a, T> {
        value: &'a dyn Descr<T>,
    }
    let text = String::from("borrowed");
    let error = ObjectError {
        value: &text.as_str(),
    };
    assert_eq!(error.to_string(), text);
}

#[test]
fn implicit_data_can_use_a_conditional_error_without_deref() {
    #[derive(Debug)]
    struct Wrapper<T: ?Sized>(Box<T>);
    impl<T: fmt::Display> fmt::Display for Wrapper<T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            self.0.fmt(f)
        }
    }
    impl<T: Error> Error for Wrapper<T> {}

    #[derive(Debug, Snafu)]
    struct ContextError<T: ?Sized + snafu::AsErrorSource> {
        backtrace: snafu::Backtrace,
        source: Wrapper<T>,
    }

    let error: ContextError<_> =
        ContextSnafu.into_error(Wrapper(Box::new(std::io::Error::other("cause"))));
    assert!(error.backtrace().is_some());
    assert!(error.source().unwrap().is::<Wrapper<std::io::Error>>());
}

#[test]
fn empty_error_bounds_allow_a_direct_source_without_deref() {
    #[derive(Debug)]
    struct Wrapper<T: ?Sized>(Box<T>);
    impl<T: ?Sized + snafu::AsErrorSource> snafu::AsErrorSource for Wrapper<T> {
        fn as_error_source(&self) -> &(dyn Error + 'static) {
            self.0.as_ref().as_error_source()
        }
    }

    #[derive(Debug, Snafu)]
    #[snafu(error_bounds())]
    struct WrappedError<T: ?Sized + snafu::AsErrorSource> {
        source: Wrapper<T>,
        backtrace: snafu::Backtrace,
    }

    let source: Box<dyn Error> = Box::new(std::io::Error::other("cause"));
    let error: WrappedError<dyn Error> = WrappedSnafu.into_error(Wrapper(source));
    assert!(error.backtrace().is_some());
    assert!(error.source().unwrap().is::<std::io::Error>());
}

#[test]
fn prelude_reexports_forward_to_the_borrowed_source() {
    use snafu::FromString;
    use std::prelude::v1;

    #[derive(Debug, Snafu)]
    struct PreludeError<T: ?Sized> {
        source: std::prelude::v1::Box<T>,
        backtrace: snafu::Backtrace,
    }

    #[derive(Debug, Snafu)]
    #[snafu(whatever, display("{message}"))]
    struct MessageError<E> {
        #[snafu(source(from(E, Some)))]
        source: std::prelude::v1::Option<E>,
        message: String,
    }

    let source: Box<dyn Error> = Box::new(std::io::Error::other("cause"));
    let error: PreludeError<dyn Error> = PreludeSnafu.into_error(source);
    assert!(error.source().unwrap().is::<std::io::Error>());
    let message = MessageError::with_source(error, "outer".into());
    assert!(message.source().unwrap().is::<PreludeError<dyn Error>>());
    assert!(
        MessageError::<std::io::Error>::without_source("empty".into())
            .source()
            .is_none()
    );

    #[derive(Debug, Snafu)]
    #[snafu(whatever, display("{message}"))]
    struct ImportedError<E: ?Sized> {
        #[snafu(source(from(v1::Box<E>, Some)))]
        source: v1::Option<v1::Box<E>>,
        message: String,
        backtrace: snafu::Backtrace,
    }
    let source: Box<dyn Error> = Box::new(std::io::Error::other("cause"));
    let error = ImportedError::with_source(source, "outer".into());
    assert!(error.source().unwrap().is::<std::io::Error>());
}

#[test]
fn type_macro_arguments_can_name_generic_fields_and_sources() {
    macro_rules! id {
        ($ty:ty) => {
            $ty
        };
    }

    #[derive(Snafu)]
    #[snafu(display("{value}"))]
    struct MacroError<T, E> {
        value: id!(T),
        source: id!(E),
    }

    impl<T: fmt::Debug, E: fmt::Debug> fmt::Debug for MacroError<T, E> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_tuple("MacroError")
                .field(&self.value)
                .field(&self.source)
                .finish()
        }
    }

    let error: MacroError<u32, _> =
        MacroSnafu { value: 42u32 }.into_error(std::io::Error::other("cause"));
    assert_eq!(error.to_string(), "42");
    assert!(error.source().unwrap().is::<std::io::Error>());

    macro_rules! bounded {
        ($ty:ident: $bound:path) => {
            $ty
        };
    }
    #[derive(Snafu)]
    #[snafu(display("{value}"))]
    struct BoundedError<T> {
        value: bounded!(T: fmt::Display),
    }
    assert_eq!(BoundedError { value: 42 }.to_string(), "42");
}

#[cfg(feature = "unstable-provider-api")]
#[test]
fn provider_bounds_accept_elided_references() {
    use std::borrow::Cow;
    use std::error::request_value;

    #[derive(Debug, Snafu)]
    #[snafu(provide(&T => *data))]
    struct StaticError<T: 'static> {
        data: &'static T,
    }

    #[derive(Debug, Snafu)]
    #[snafu(source(from(exact)), provide(Option<&T> => Some(*v)))]
    struct PublicError<T: 'static>(&'static T);

    let error = StaticError { data: &42u32 };
    assert_eq!(request_value::<&u32>(&error), Some(&42));

    macro_rules! id {
        ($ty:ty) => {
            $ty
        };
    }
    #[derive(Debug, Snafu)]
    #[snafu(provide(Cow<'_, T> => Cow::Borrowed(*data)), provide(id!(&T) => *data))]
    struct BorrowedDataError<T: Clone + 'static> {
        data: &'static T,
    }
    let borrowed = BorrowedDataError { data: &42u32 };
    assert_eq!(
        request_value::<Cow<'_, u32>>(&borrowed),
        Some(Cow::Borrowed(&42))
    );
    assert_eq!(request_value::<&u32>(&borrowed), Some(&42));
    static LEAF: LeafError = LeafError;
    #[derive(Debug, Snafu)]
    struct LeafError;
    let public = PublicError(&LEAF);
    assert!(std::ptr::eq(
        request_value::<Option<&LeafError>>(&public)
            .unwrap()
            .unwrap(),
        &LEAF
    ));
}

#[cfg(feature = "unstable-provider-api")]
#[test]
fn provider_lifetimes_avoid_higher_ranked_binders() {
    use std::error::{request_ref, request_value};

    #[derive(Debug, Snafu)]
    struct CallbackError<'__snafu> {
        label: &'__snafu str,
        #[snafu(provide)]
        callback: for<'__snafu_> fn(&'__snafu_ str),
    }

    #[derive(Debug, Snafu)]
    #[snafu(source(from(exact)), provide(for<'__snafu> fn(&'__snafu str) => check))]
    struct PublicError(LeafError);

    #[derive(Debug, Snafu)]
    struct LeafError;

    fn check(s: &str) {
        assert_eq!(s, "called");
    }
    let error = CallbackError {
        label: "called",
        callback: check,
    };
    request_ref::<fn(&str)>(&error).unwrap()(error.label);
    let public = PublicError(LeafError);
    request_value::<fn(&str)>(&public).unwrap()("called");
}
