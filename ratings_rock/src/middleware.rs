// Copyright 2024 Canonical Ltd.
// See LICENSE file for licensing details.

//! A custom Tower [Layer] for validating jwt tokens and attaching the decoded claim to incoming
//! requests.
use crate::jwt::{Claims, JwtVerifier};
use futures::future::Either;
use http::{HeaderMap, Request, Response, header::AUTHORIZATION};
use std::{
    future::{Ready, ready},
    sync::Arc,
    task::{Context, Poll},
};
use tonic::Status;
use tower::{Layer, Service};

/// The paths which are accessible without authentication
pub const PUBLIC_PATHS: [&str; 1] = ["ratings.features.user.User/Authenticate"];

#[derive(Clone)]
pub struct AuthLayer {
    verifier: Arc<JwtVerifier>,
}

impl AuthLayer {
    pub fn new(verifier: JwtVerifier) -> Self {
        Self {
            verifier: Arc::new(verifier),
        }
    }
}

impl<S> Layer<S> for AuthLayer {
    type Service = AuthMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        AuthMiddleware {
            inner,
            verifier: self.verifier.clone(),
        }
    }
}

#[derive(Clone)]
pub struct AuthMiddleware<S> {
    inner: S,
    verifier: Arc<JwtVerifier>,
}

impl<S> AuthMiddleware<S> {
    fn authenticate(&self, headers: &HeaderMap) -> Result<Claims, Status> {
        let header = headers
            .get(AUTHORIZATION)
            .ok_or_else(|| Status::unauthenticated("missing auth header"))?
            .to_str()
            .map_err(|_| Status::unauthenticated("malformed auth header"))?;
        let mut parts = header.split_whitespace();
        let (Some(_), Some(token), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(Status::unauthenticated("malformed auth header"));
        };
        self.verifier
            .decode(token)
            .map_err(|_| Status::unauthenticated("invalid auth header"))
    }
}
impl<S, T, U> Service<Request<T>> for AuthMiddleware<S>
where
    S: Service<Request<T>, Response = Response<U>>,
    U: Default,
{
    type Response = Response<U>;
    type Error = S::Error;
    type Future = Either<S::Future, Ready<Result<Self::Response, Self::Error>>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut req: Request<T>) -> Self::Future {
        if !PUBLIC_PATHS.iter().any(|s| req.uri().path().ends_with(s)) {
            match self.authenticate(req.headers()) {
                Ok(claims) => {
                    req.extensions_mut().insert(claims);
                }
                // Authentication failures are gRPC responses, not Tower transport errors.
                Err(status) => return Either::Right(ready(Ok(status.into_http()))),
            }
        }

        Either::Left(self.inner.call(req))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tonic::{Code, body::Body, service::Routes};

    #[tokio::test]
    async fn auth_failures_return_grpc_status_instead_of_transport_errors() {
        let verifier = JwtVerifier::from_secret(&"dGVzdA==".parse().unwrap()).unwrap();
        let mut service = AuthLayer::new(verifier).layer(Routes::default());

        for header in [None, Some("Bearer"), Some("Bearer invalid")] {
            let mut request = Request::post("/ratings.features.app.App/GetRating");
            if let Some(value) = header {
                request = request.header(AUTHORIZATION, value);
            }
            let response = service
                .call(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = Status::from_header_map(response.headers()).unwrap();
            assert_eq!(status.code(), Code::Unauthenticated);
        }
    }
}
