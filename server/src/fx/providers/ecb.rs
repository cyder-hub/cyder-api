use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use bytes::BytesMut;
use chrono::NaiveDate;
use futures::StreamExt;
use reqwest::{Client, StatusCode, Url, header};
use sha2::{Digest, Sha256};
use tokio::time::{Instant, timeout_at};

use crate::{
    cost::rate_card::CurrencyCode,
    database::fx_rate::FxAutomaticObservationInput,
    fx::{FxFactCandidate, FxObservationCandidate, FxRatePair, FxRatio, triangulate_common_base},
    schema::enum_def::{FxRateDerivation, FxRateProvider},
};

use super::super::provider::{FxProviderError, FxRateProviderAdapter};

pub const ECB_ENDPOINT: &str = "https://data-api.ecb.europa.eu/service/data/EXR/D..EUR.SP00.A?lastNObservations=1&format=csvdata&detail=dataonly";
pub const ECB_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub const ECB_TOTAL_TIMEOUT: Duration = Duration::from_secs(10);
pub const ECB_MAX_BODY_BYTES: usize = 1_048_576;
pub const ECB_MAX_REDIRECTS: usize = 2;
pub const ECB_MAX_SERIES: usize = 256;
pub const ECB_MAX_OBSERVATIONS: usize = 512;
pub const ECB_MAX_DECIMAL_PLACES: usize = 12;

const REQUIRED_HEADERS: [&str; 8] = [
    "KEY",
    "FREQ",
    "CURRENCY",
    "CURRENCY_DENOM",
    "EXR_TYPE",
    "EXR_SUFFIX",
    "TIME_PERIOD",
    "OBS_VALUE",
];

#[derive(Clone, Debug)]
pub struct EcbRateProvider {
    endpoint: Url,
    timeout: Duration,
    enforce_production_origin: bool,
}

impl EcbRateProvider {
    pub fn new() -> Self {
        Self {
            endpoint: Url::parse(ECB_ENDPOINT).expect("fixed ECB endpoint must be a valid URL"),
            timeout: ECB_TOTAL_TIMEOUT,
            enforce_production_origin: true,
        }
    }

    #[cfg(test)]
    fn new_for_test(endpoint: Url, timeout: Duration) -> Self {
        Self {
            endpoint,
            timeout,
            enforce_production_origin: false,
        }
    }

    fn redirect_is_allowed(&self, url: &Url) -> bool {
        if self.enforce_production_origin {
            url.scheme() == "https"
                && url.host_str() == Some("data-api.ecb.europa.eu")
                && url.port_or_known_default() == Some(443)
                && url.username().is_empty()
                && url.password().is_none()
        } else {
            url.origin() == self.endpoint.origin()
        }
    }

    async fn fetch_body(&self, client: &Client) -> Result<Vec<u8>, FxProviderError> {
        let deadline = Instant::now() + self.timeout;
        let mut current = self.endpoint.clone();
        for redirect_count in 0..=ECB_MAX_REDIRECTS {
            let response = timeout_at(
                deadline,
                client
                    .get(current.clone())
                    .header(header::ACCEPT, "text/csv")
                    .header(header::USER_AGENT, "cyder-api-fx/1")
                    .send(),
            )
            .await
            .map_err(|_| FxProviderError::Timeout)?
            .map_err(|error| {
                if error.is_timeout() {
                    FxProviderError::Timeout
                } else {
                    FxProviderError::Transport
                }
            })?;

            if response.status().is_redirection() {
                if redirect_count == ECB_MAX_REDIRECTS {
                    return Err(FxProviderError::Redirect);
                }
                let location = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or(FxProviderError::Redirect)?;
                let next = current
                    .join(location)
                    .map_err(|_| FxProviderError::Redirect)?;
                if !self.redirect_is_allowed(&next) {
                    return Err(FxProviderError::Redirect);
                }
                current = next;
                continue;
            }
            if response.status() != StatusCode::OK {
                return Err(FxProviderError::HttpStatus);
            }
            validate_response_headers(&response)?;
            let mut bytes = BytesMut::new();
            let mut stream = response.bytes_stream();
            while let Some(chunk) = timeout_at(deadline, stream.next())
                .await
                .map_err(|_| FxProviderError::Timeout)?
            {
                let chunk = chunk.map_err(|_| FxProviderError::Body)?;
                let next_len = bytes
                    .len()
                    .checked_add(chunk.len())
                    .ok_or(FxProviderError::BodyTooLarge)?;
                if next_len > ECB_MAX_BODY_BYTES {
                    return Err(FxProviderError::BodyTooLarge);
                }
                bytes.extend_from_slice(&chunk);
            }
            return Ok(bytes.to_vec());
        }
        Err(FxProviderError::Redirect)
    }
}

impl Default for EcbRateProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl FxRateProviderAdapter for EcbRateProvider {
    fn provider(&self) -> FxRateProvider {
        FxRateProvider::Ecb
    }

    async fn fetch(
        &self,
        client: Arc<Client>,
        fetched_at: i64,
        server_local_date: NaiveDate,
    ) -> Result<FxAutomaticObservationInput, FxProviderError> {
        if fetched_at < 0 {
            return Err(FxProviderError::InvalidObservation);
        }
        let body = self.fetch_body(&client).await?;
        parse_ecb_csv(&body, fetched_at, server_local_date)
    }
}

fn validate_response_headers(response: &reqwest::Response) -> Result<(), FxProviderError> {
    if response
        .content_length()
        .is_some_and(|length| length > ECB_MAX_BODY_BYTES as u64)
    {
        return Err(FxProviderError::BodyTooLarge);
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .ok_or(FxProviderError::ContentType)?;
    if content_type != "text/csv" && content_type != "application/vnd.sdmx.data+csv" {
        return Err(FxProviderError::ContentType);
    }
    if response
        .headers()
        .get(header::CONTENT_ENCODING)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| !value.eq_ignore_ascii_case("identity"))
    {
        return Err(FxProviderError::ContentEncoding);
    }
    Ok(())
}

pub fn parse_ecb_csv(
    body: &[u8],
    fetched_at: i64,
    server_local_date: NaiveDate,
) -> Result<FxAutomaticObservationInput, FxProviderError> {
    if body.is_empty() || body.len() > ECB_MAX_BODY_BYTES || fetched_at < 0 {
        return Err(if body.len() > ECB_MAX_BODY_BYTES {
            FxProviderError::BodyTooLarge
        } else {
            FxProviderError::InvalidCsv
        });
    }
    let mut reader = csv::ReaderBuilder::new().flexible(false).from_reader(body);
    let headers = reader
        .headers()
        .map_err(|_| FxProviderError::InvalidCsv)?
        .clone();
    let columns = validate_headers(&headers)?;
    let mut series = BTreeSet::new();
    let mut observations = BTreeMap::<NaiveDate, BTreeMap<String, FxRatio>>::new();
    let mut observation_count = 0_usize;
    for record in reader.records() {
        let record = record.map_err(|_| FxProviderError::InvalidCsv)?;
        observation_count = observation_count
            .checked_add(1)
            .ok_or(FxProviderError::ResponseLimit)?;
        if observation_count > ECB_MAX_OBSERVATIONS {
            return Err(FxProviderError::ResponseLimit);
        }
        let value = |name: &str| {
            columns
                .get(name)
                .and_then(|index| record.get(*index))
                .ok_or(FxProviderError::InvalidCsv)
        };
        let key = value("KEY")?;
        let currency = value("CURRENCY")?;
        if value("FREQ")? != "D"
            || value("CURRENCY_DENOM")? != "EUR"
            || value("EXR_TYPE")? != "SP00"
            || value("EXR_SUFFIX")? != "A"
            || key != format!("EXR.D.{currency}.EUR.SP00.A")
            || currency.len() != 3
            || !currency.bytes().all(|byte| byte.is_ascii_uppercase())
            || currency == "EUR"
        {
            return Err(FxProviderError::InvalidCsv);
        }
        series.insert(key.to_string());
        if series.len() > ECB_MAX_SERIES {
            return Err(FxProviderError::ResponseLimit);
        }
        let provider_date = NaiveDate::parse_from_str(value("TIME_PERIOD")?, "%Y-%m-%d")
            .map_err(|_| FxProviderError::InvalidCsv)?;
        let ratio = parse_decimal_ratio(value("OBS_VALUE")?)?;
        if observations
            .entry(provider_date)
            .or_default()
            .insert(currency.to_string(), ratio)
            .is_some()
        {
            return Err(FxProviderError::InvalidCsv);
        }
    }
    let (provider_date, raw_legs) = observations
        .last_key_value()
        .ok_or(FxProviderError::InvalidCsv)?;
    let mut legs = BTreeMap::<CurrencyCode, FxRatio>::new();
    for (currency, ratio) in raw_legs {
        let currency = CurrencyCode::parse(currency).map_err(|_| FxProviderError::InvalidCsv)?;
        legs.insert(currency, *ratio);
    }
    let cny = CurrencyCode::parse("CNY").expect("CNY is in the frozen ISO registry");
    let usd = CurrencyCode::parse("USD").expect("USD is in the frozen ISO registry");
    if !legs.contains_key(&cny) || !legs.contains_key(&usd) {
        return Err(FxProviderError::MissingAccountTarget);
    }
    let facts = build_facts(&legs, &cny, &usd)?;
    let candidate = FxObservationCandidate::automatic(
        FxRateProvider::Ecb,
        *provider_date,
        server_local_date,
        fetched_at,
        facts,
    )
    .map_err(|_| FxProviderError::InvalidObservation)?;
    let source_fingerprint = normalized_fingerprint(*provider_date, &legs);
    let raw_sha256 = format!("{:x}", Sha256::digest(body));
    FxAutomaticObservationInput::try_new(
        candidate,
        fetched_at,
        fetched_at,
        source_fingerprint,
        Some(raw_sha256),
    )
    .map_err(|_| FxProviderError::InvalidObservation)
}

fn validate_headers(
    headers: &csv::StringRecord,
) -> Result<BTreeMap<String, usize>, FxProviderError> {
    if headers.len() != REQUIRED_HEADERS.len() {
        return Err(FxProviderError::InvalidCsv);
    }
    let mut columns = BTreeMap::new();
    for (index, header) in headers.iter().enumerate() {
        if !REQUIRED_HEADERS.contains(&header)
            || columns.insert(header.to_string(), index).is_some()
        {
            return Err(FxProviderError::InvalidCsv);
        }
    }
    Ok(columns)
}

fn parse_decimal_ratio(value: &str) -> Result<FxRatio, FxProviderError> {
    let (whole, fractional) = match value.split_once('.') {
        Some((whole, fractional)) => (whole, fractional),
        None => (value, ""),
    };
    if whole.is_empty()
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || (!fractional.is_empty() && !fractional.bytes().all(|byte| byte.is_ascii_digit()))
        || value.matches('.').count() > 1
        || fractional.len() > ECB_MAX_DECIMAL_PLACES
    {
        return Err(FxProviderError::InvalidRate);
    }
    let denominator = 10_i64
        .checked_pow(u32::try_from(fractional.len()).map_err(|_| FxProviderError::InvalidRate)?)
        .ok_or(FxProviderError::InvalidRate)?;
    let digits = format!("{whole}{fractional}");
    let numerator = digits
        .parse::<i128>()
        .ok()
        .and_then(|value| i64::try_from(value).ok())
        .ok_or(FxProviderError::InvalidRate)?;
    FxRatio::try_new(numerator, denominator).map_err(|_| FxProviderError::InvalidRate)
}

fn build_facts(
    legs: &BTreeMap<CurrencyCode, FxRatio>,
    cny: &CurrencyCode,
    usd: &CurrencyCode,
) -> Result<Vec<FxFactCandidate>, FxProviderError> {
    let eur = CurrencyCode::parse("EUR").expect("EUR is in the frozen ISO registry");
    let mut facts = Vec::with_capacity(legs.len() * 4);
    let mut direct_ordinals = BTreeMap::<CurrencyCode, u16>::new();
    for (currency, ratio) in legs {
        let ordinal = u16::try_from(facts.len()).map_err(|_| FxProviderError::ResponseLimit)?;
        direct_ordinals.insert(currency.clone(), ordinal);
        facts.push(
            FxFactCandidate::try_new(
                FxRatePair::try_new(eur.clone(), currency.clone())
                    .map_err(|_| FxProviderError::InvalidObservation)?,
                *ratio,
                FxRateDerivation::Direct,
                vec![],
            )
            .map_err(|_| FxProviderError::InvalidObservation)?,
        );
    }
    for (currency, ratio) in legs {
        facts.push(
            FxFactCandidate::try_new(
                FxRatePair::try_new(currency.clone(), eur.clone())
                    .map_err(|_| FxProviderError::InvalidObservation)?,
                ratio.inverse(),
                FxRateDerivation::Inverse,
                vec![direct_ordinals[currency]],
            )
            .map_err(|_| FxProviderError::InvalidObservation)?,
        );
    }
    for (source, source_ratio) in legs {
        for target in [cny, usd] {
            if source == target {
                continue;
            }
            let target_ratio = legs[target];
            let ratio = triangulate_common_base(*source_ratio, target_ratio)
                .map_err(|_| FxProviderError::InvalidRate)?;
            facts.push(
                FxFactCandidate::try_new(
                    FxRatePair::try_new(source.clone(), target.clone())
                        .map_err(|_| FxProviderError::InvalidObservation)?,
                    ratio,
                    FxRateDerivation::Triangulated,
                    vec![direct_ordinals[source], direct_ordinals[target]],
                )
                .map_err(|_| FxProviderError::InvalidObservation)?,
            );
        }
    }
    Ok(facts)
}

fn normalized_fingerprint(
    provider_date: NaiveDate,
    legs: &BTreeMap<CurrencyCode, FxRatio>,
) -> String {
    let mut canonical = format!("ecb-observation:v1\nprovider-date:{provider_date}\n");
    for (currency, ratio) in legs {
        canonical.push_str(&format!(
            "EUR/{currency}:{}/{}\n",
            ratio.numerator(),
            ratio.denominator()
        ));
    }
    format!("{:x}", Sha256::digest(canonical.as_bytes()))
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    const OFFICIAL_SHAPE: &str = "KEY,FREQ,CURRENCY,CURRENCY_DENOM,EXR_TYPE,EXR_SUFFIX,TIME_PERIOD,OBS_VALUE\nEXR.D.CNY.EUR.SP00.A,D,CNY,EUR,SP00,A,2026-08-21,7.8624\nEXR.D.CNY.EUR.SP00.A,D,CNY,EUR,SP00,A,2026-08-24,7.8414\nEXR.D.USD.EUR.SP00.A,D,USD,EUR,SP00,A,2026-08-21,1.1699\nEXR.D.USD.EUR.SP00.A,D,USD,EUR,SP00,A,2026-08-24,1.1664\n";

    fn local_date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 8, 25).unwrap()
    }

    #[test]
    fn official_csv_shape_selects_one_provider_date_and_derives_account_pairs_exactly() {
        let input = parse_ecb_csv(OFFICIAL_SHAPE.as_bytes(), 100, local_date()).unwrap();
        let candidate = input.candidate();
        assert_eq!(
            candidate.provider_date(),
            Some(NaiveDate::from_ymd_opt(2026, 8, 24).unwrap())
        );
        assert_eq!(candidate.facts().len(), 6);
        let usd_cny = candidate
            .facts()
            .iter()
            .find(|fact| {
                fact.pair().base().as_str() == "USD" && fact.pair().quote().as_str() == "CNY"
            })
            .unwrap();
        assert_eq!(usd_cny.derivation(), FxRateDerivation::Triangulated);
        assert_eq!(usd_cny.ratio(), FxRatio::try_new(78_414, 11_664).unwrap());
    }

    #[test]
    fn parser_accepts_reordered_fields_and_rejects_invalid_rows_and_limits() {
        let reordered = "OBS_VALUE,TIME_PERIOD,EXR_SUFFIX,EXR_TYPE,CURRENCY_DENOM,CURRENCY,FREQ,KEY\n7.8414,2026-08-24,A,SP00,EUR,CNY,D,EXR.D.CNY.EUR.SP00.A\n1.1664,2026-08-24,A,SP00,EUR,USD,D,EXR.D.USD.EUR.SP00.A\n";
        assert!(parse_ecb_csv(reordered.as_bytes(), 1, local_date()).is_ok());
        for invalid in [
            "",
            "KEY,FREQ,CURRENCY,CURRENCY_DENOM,EXR_TYPE,EXR_SUFFIX,TIME_PERIOD,OBS_VALUE\nEXR.D.CNY.EUR.SP00.A,D,CNY,EUR,SP00,A,2026-08-24,-1\n",
            "KEY,FREQ,CURRENCY,CURRENCY_DENOM,EXR_TYPE,EXR_SUFFIX,TIME_PERIOD,OBS_VALUE\nEXR.D.CNY.EUR.SP00.A,D,CNY,EUR,SP00,A,2026-08-24,1.1234567890123\n",
            "KEY,FREQ,CURRENCY,CURRENCY_DENOM,EXR_TYPE,EXR_SUFFIX,TIME_PERIOD,OBS_VALUE\nEXR.D.CNY.EUR.SP00.A,D,CNY,EUR,SP00,A,2026-08-24,7\nEXR.D.CNY.EUR.SP00.A,D,CNY,EUR,SP00,A,2026-08-24,8\nEXR.D.USD.EUR.SP00.A,D,USD,EUR,SP00,A,2026-08-24,1\n",
        ] {
            assert!(parse_ecb_csv(invalid.as_bytes(), 1, local_date()).is_err());
        }
        let missing_usd = "KEY,FREQ,CURRENCY,CURRENCY_DENOM,EXR_TYPE,EXR_SUFFIX,TIME_PERIOD,OBS_VALUE\nEXR.D.CNY.EUR.SP00.A,D,CNY,EUR,SP00,A,2026-08-24,7\n";
        assert!(matches!(
            parse_ecb_csv(missing_usd.as_bytes(), 1, local_date()),
            Err(FxProviderError::MissingAccountTarget)
        ));

        let header = "KEY,FREQ,CURRENCY,CURRENCY_DENOM,EXR_TYPE,EXR_SUFFIX,TIME_PERIOD,OBS_VALUE\n";
        let code = |index: usize| {
            let first = char::from(b'A' + u8::try_from(index / (26 * 26)).unwrap());
            let second = char::from(b'A' + u8::try_from((index / 26) % 26).unwrap());
            let third = char::from(b'A' + u8::try_from(index % 26).unwrap());
            format!("{first}{second}{third}")
        };
        let mut too_many_series = header.to_string();
        for index in 0..=ECB_MAX_SERIES {
            let currency = code(index);
            too_many_series.push_str(&format!(
                "EXR.D.{currency}.EUR.SP00.A,D,{currency},EUR,SP00,A,2026-08-24,1\n"
            ));
        }
        assert!(matches!(
            parse_ecb_csv(too_many_series.as_bytes(), 1, local_date()),
            Err(FxProviderError::ResponseLimit)
        ));

        let mut too_many_observations = header.to_string();
        for index in 0..=ECB_MAX_OBSERVATIONS {
            let currency = code(index % ECB_MAX_SERIES);
            let day = 22 + index / ECB_MAX_SERIES;
            too_many_observations.push_str(&format!(
                "EXR.D.{currency}.EUR.SP00.A,D,{currency},EUR,SP00,A,2026-08-{day:02},1\n"
            ));
        }
        assert!(matches!(
            parse_ecb_csv(too_many_observations.as_bytes(), 1, local_date()),
            Err(FxProviderError::ResponseLimit)
        ));
    }

    async fn serve(responses: Vec<String>) -> Url {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for response in responses {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0_u8; 2048];
                let _ = socket.read(&mut request).await.unwrap();
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });
        Url::parse(&format!("http://{address}/start")).unwrap()
    }

    fn test_client() -> Arc<Client> {
        Arc::new(
            Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap(),
        )
    }

    #[tokio::test]
    async fn adapter_follows_two_same_origin_redirects_and_enforces_http_safety() {
        let body = OFFICIAL_SHAPE;
        let endpoint = serve(vec![
            "HTTP/1.1 302 Found\r\nLocation: /middle\r\nContent-Length: 0\r\n\r\n".into(),
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: /data\r\nContent-Length: 0\r\n\r\n"
                .into(),
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/csv\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        ])
        .await;
        let adapter = EcbRateProvider::new_for_test(endpoint, Duration::from_secs(1));
        assert!(
            adapter
                .fetch(test_client(), 100, local_date())
                .await
                .is_ok()
        );

        let cross_origin = serve(vec![
            "HTTP/1.1 302 Found\r\nLocation: https://example.com/data\r\nContent-Length: 0\r\n\r\n"
                .into(),
        ])
        .await;
        let adapter = EcbRateProvider::new_for_test(cross_origin, Duration::from_secs(1));
        assert!(matches!(
            adapter.fetch(test_client(), 100, local_date()).await,
            Err(FxProviderError::Redirect)
        ));

        let wrong_type = serve(vec![format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )])
        .await;
        let adapter = EcbRateProvider::new_for_test(wrong_type, Duration::from_secs(1));
        assert!(matches!(
            adapter.fetch(test_client(), 100, local_date()).await,
            Err(FxProviderError::ContentType)
        ));

        let oversized = serve(vec![format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/csv\r\nContent-Length: {}\r\n\r\n",
            ECB_MAX_BODY_BYTES + 1
        )])
        .await;
        let adapter = EcbRateProvider::new_for_test(oversized, Duration::from_secs(1));
        assert!(matches!(
            adapter.fetch(test_client(), 100, local_date()).await,
            Err(FxProviderError::BodyTooLarge)
        ));

        let excessive_redirects = serve(vec![
            "HTTP/1.1 302 Found\r\nLocation: /one\r\nContent-Length: 0\r\n\r\n".into(),
            "HTTP/1.1 302 Found\r\nLocation: /two\r\nContent-Length: 0\r\n\r\n".into(),
            "HTTP/1.1 302 Found\r\nLocation: /three\r\nContent-Length: 0\r\n\r\n".into(),
        ])
        .await;
        let adapter = EcbRateProvider::new_for_test(excessive_redirects, Duration::from_secs(1));
        assert!(matches!(
            adapter.fetch(test_client(), 100, local_date()).await,
            Err(FxProviderError::Redirect)
        ));
    }

    #[tokio::test]
    async fn adapter_total_timeout_covers_headers_and_body() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(1)).await;
        });
        let adapter = EcbRateProvider::new_for_test(
            Url::parse(&format!("http://{address}/slow")).unwrap(),
            Duration::from_millis(25),
        );
        assert!(matches!(
            adapter.fetch(test_client(), 100, local_date()).await,
            Err(FxProviderError::Timeout)
        ));
    }
}
