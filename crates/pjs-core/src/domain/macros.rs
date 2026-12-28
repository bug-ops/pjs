//! GAT macro utilities for domain port declarations
//!
//! This module provides macros that simplify the declaration of GAT-based
//! domain ports by eliminating boilerplate while preserving zero-cost abstractions.
//!
//! # Overview
//!
//! The `gat_port!` macro converts ergonomic `async fn` syntax into trait
//! methods returning `impl Future<..> + Send` (return-position `impl Trait` in
//! traits, stable). Dispatch stays static and monomorphized, and implementors
//! may write plain `async fn`.
//!
//! # Example
//!
//! ```ignore
//! gat_port! {
//!     /// My domain port with async methods
//!     pub trait MyPort {
//!         /// Process an item
//!         async fn process(&self, item: Item) -> ();
//!         /// Fetch a result
//!         async fn fetch(&self, id: u64) -> Option<Item>;
//!     }
//! }
//! ```
//!
//! Expands to:
//!
//! ```ignore
//! pub trait MyPort: Send + Sync {
//!     fn process(&self, item: Item) -> impl Future<Output = DomainResult<()>> + Send;
//!     fn fetch(&self, id: u64) -> impl Future<Output = DomainResult<Option<Item>>> + Send;
//! }
//! ```

/// Macro for declaring GAT-based domain ports with async fn syntax
///
/// Converts ergonomic async fn declarations into traits whose methods return
/// `impl Future + Send`. All methods return `DomainResult<T>`.
///
/// # Syntax
///
/// ```ignore
/// gat_port! {
///     $(#[doc = "..."])*
///     pub trait TraitName {
///         $(#[doc = "..."])*
///         async fn method_name(&self, arg: Type, ...) -> ReturnType;
///         // or
///         async fn method_name(&mut self, arg: Type, ...) -> ReturnType;
///         // or, with type parameters
///         async fn method_name<T: Bound>(&self, arg: Type, ...) -> ReturnType;
///     }
/// }
/// ```
///
/// # Generated Code
///
/// For each `async fn method_name(...)` the macro generates
/// `fn method_name(...) -> impl Future<Output = DomainResult<T>> + Send;`.
///
/// # Features
///
/// - Supports both `&self` and `&mut self` receivers
/// - Preserves all doc comments and attributes
/// - Automatically adds `Send + Sync` supertrait to the trait
/// - Every returned future is `Send` and captures all argument lifetimes
#[macro_export]
macro_rules! gat_port {
    (
        $(#[$trait_meta:meta])*
        $vis:vis trait $trait_name:ident {
            $(
                $(#[$method_meta:meta])*
                async fn $method:ident
                    $(<$($param:ident $(: $bound:path)?),+>)?
                    ( $($args:tt)* ) -> $ret:ty;
            )*
        }
    ) => {
        $(#[$trait_meta])*
        $vis trait $trait_name: ::std::marker::Send + ::std::marker::Sync {
            $(
                $(#[$method_meta])*
                fn $method $(<$($param $(: $bound)?),+>)? ( $($args)* ) -> impl ::core::future::Future<
                    Output = $crate::domain::DomainResult<$ret>
                > + ::core::marker::Send;
            )*
        }
    };
}

// Re-export macro at crate level for convenience
pub use gat_port;

#[cfg(test)]
mod tests {
    use crate::domain::DomainResult;

    // Test that gat_port! generates valid trait definitions
    gat_port! {
        /// Test trait for unit return type
        pub trait TestUnitPort {
            /// Method returning unit
            async fn do_something(&self) -> ();
        }
    }

    // Test with arguments
    gat_port! {
        /// Test trait with arguments
        pub trait TestArgsPort {
            /// Method with multiple arguments
            async fn process(&self, id: u64, name: String) -> String;
        }
    }

    // Test with mut self
    gat_port! {
        /// Test trait with mutable receiver
        pub trait TestMutPort {
            /// Method requiring mutable access
            async fn mutate(&mut self, value: i32) -> ();
        }
    }

    // Test mixed methods
    gat_port! {
        /// Test trait with both &self and &mut self
        pub trait TestMixedPort {
            /// Immutable method
            async fn read(&self) -> String;
            /// Mutable method
            async fn write(&mut self, data: String) -> ();
        }
    }

    struct MockUnitPort;

    impl TestUnitPort for MockUnitPort {
        async fn do_something(&self) -> DomainResult<()> {
            Ok(())
        }
    }

    struct MockArgsPort;

    impl TestArgsPort for MockArgsPort {
        async fn process(&self, _id: u64, name: String) -> DomainResult<String> {
            Ok(name)
        }
    }

    struct MockMutPort {
        value: i32,
    }

    impl TestMutPort for MockMutPort {
        async fn mutate(&mut self, value: i32) -> DomainResult<()> {
            self.value = value;
            Ok(())
        }
    }

    struct MockMixedPort {
        data: String,
    }

    impl TestMixedPort for MockMixedPort {
        async fn read(&self) -> DomainResult<String> {
            Ok(self.data.clone())
        }

        async fn write(&mut self, data: String) -> DomainResult<()> {
            self.data = data;
            Ok(())
        }
    }

    #[tokio::test]
    async fn test_gat_port_unit() {
        let port = MockUnitPort;
        port.do_something().await.unwrap();
    }

    #[tokio::test]
    async fn test_gat_port_args() {
        let port = MockArgsPort;
        let result = port.process(42, "test".to_string()).await.unwrap();
        assert_eq!(result, "test");
    }

    #[tokio::test]
    async fn test_gat_port_mut() {
        let mut port = MockMutPort { value: 0 };
        port.mutate(42).await.unwrap();
        assert_eq!(port.value, 42);
    }

    #[tokio::test]
    async fn test_gat_port_mixed() {
        let mut port = MockMixedPort {
            data: "initial".to_string(),
        };

        let value = port.read().await.unwrap();
        assert_eq!(value, "initial");

        port.write("updated".to_string()).await.unwrap();

        let value = port.read().await.unwrap();
        assert_eq!(value, "updated");
    }
}
