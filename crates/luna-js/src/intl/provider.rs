//! The data Intl's constructors load: one provider a runtime holds, which its embedder chooses.
//!
//! Natively it is every locale's compiled data. A blob of some languages' data (ICU4X's
//! postcard blob, as [`export_blob`] writes it) can be laid over it instead: then dates,
//! collation, lists, display names, relative times, units, currencies, durations and compact
//! numbers come from the blob alone, along each locale's fallback chain, and the languages
//! the blob holds are what every constructor negotiates over. Plural rules, decimal symbols and
//! digits, calendars, time zones, case mapping and segmentation stay compiled on every target.
//! In wasm32 the components a blob carries have no compiled data, so without a blob their
//! constructors find no data.

use icu_provider::prelude::*;
use icu_provider_blob::BlobDataProvider;

use icu_locale_core::LanguageIdentifier;

use super::locale::Locale;

/// The data a runtime's Intl reads: compiled, or a blob over the compiled plural and decimal
/// data.
pub struct Data {
    blob: Option<BlobDataProvider>,
    /// A blob's locales: those it holds data of their own for, with their likely subtags
    /// added, and each one's without its region likewise.
    packed: Vec<LanguageIdentifier>,
}

impl Data {
    /// Every locale's compiled data (in wasm32, the components a blob would carry have none).
    pub fn compiled() -> Data {
        Data {
            blob: None,
            packed: Vec::new(),
        }
    }

    /// The data of an ICU4X blob, for the components that read one.
    pub fn from_blob(bytes: Vec<u8>) -> Result<Data, String> {
        use icu_provider::prelude::IterableDynamicDataProvider;
        let blob = BlobDataProvider::try_new_from_blob(bytes.into_boxed_slice())
            .map_err(|e| format!("Intl's data blob does not read: {e}"))?;
        let mut packed = Vec::new();
        for marker in BLOB_MARKERS {
            for id in blob.iter_ids_for_marker(*marker).into_iter().flatten() {
                let id = id.locale.into_locale().id;
                if id.language.is_unknown() {
                    continue;
                }
                let mut without_region = id.clone();
                without_region.region = None;
                for id in [id, without_region] {
                    let id = super::locale::maximized(&Locale::from(id)).id;
                    if !packed.contains(&id) {
                        packed.push(id);
                    }
                }
            }
        }
        Ok(Data {
            blob: Some(blob),
            packed,
        })
    }

    /// The languages a blob has data for, sorted, or `None` for the compiled data of every
    /// locale.
    pub(crate) fn languages(&self) -> Option<Vec<String>> {
        self.blob.as_ref()?;
        let mut languages: Vec<String> = self
            .packed
            .iter()
            .map(|id| id.language.to_string())
            .collect();
        languages.sort();
        languages.dedup();
        Some(languages)
    }

    /// Whether the data has locale data for `locale`: a locale without variants or
    /// extensions, of a place where it has a region, whose data does not fall back to the
    /// root locale. The patterns of lists stand for every service: each ICU4X component has
    /// data for the languages CLDR covers, a blob holds every component's for its languages,
    /// and every language's word for "and" differs from the root locale's comma, so its data
    /// is never folded into the root's as identical data is.
    pub fn available(&self, locale: &Locale) -> bool {
        if !locale.extensions.is_empty()
            || !locale.id.variants.is_empty()
            || locale.id.language.is_unknown()
            || locale
                .id
                .region
                .is_some_and(|region| !super::negotiate::is_place(region.as_str()))
        {
            return false;
        }
        // A blob's locale is one it holds, or one that is the same with likely subtags (`zh`
        // for `zh-CN`), not one that only falls back to it (`en-GB` to `en`).
        if self.blob.is_some()
            && !self
                .packed
                .contains(&super::locale::maximized(&Locale::from(locale.id.clone())).id)
        {
            return false;
        }
        let requested = DataLocale::from(&locale.id);
        let request = DataRequest {
            id: DataIdentifierBorrowed::for_marker_attributes_and_locale(
                icu_list::provider::ListFormatterPatterns::WIDE,
                &requested,
            ),
            metadata: {
                let mut metadata = DataRequestMetadata::default();
                metadata.silent = true;
                metadata
            },
        };
        let loaded: Result<DataResponse<icu_list::provider::ListAndV1>, _> = self.load(request);
        match loaded {
            Ok(response) => response
                .metadata
                .locale
                .is_none_or(|found| !found.language.is_unknown()),
            Err(_) => false,
        }
    }
}

/// `request`'s data from `blob`, along the locale's fallback chain as compiled data looks it
/// up: the locale the data was found for is in the response's metadata when it is not the one
/// asked for.
fn from_blob<M>(blob: &BlobDataProvider, request: DataRequest) -> Result<DataResponse<M>, DataError>
where
    M: DataMarker,
    for<'de> <M::DataStruct as icu_provider::prelude::yoke::Yokeable<'de>>::Output:
        serde::Deserialize<'de>,
{
    let provider = blob.as_deserializing();
    let found = DataProvider::<M>::load(&provider, request);
    match found {
        Err(e) if e.kind == DataErrorKind::IdentifierNotFound && !M::INFO.is_singleton => {}
        found => return found,
    }
    let fallbacker =
        icu_locale_fallback::LocaleFallbacker::new().for_config(M::INFO.fallback_config);
    let mut chain = fallbacker.fallback_for(*request.id.locale);
    loop {
        let id = DataIdentifierBorrowed::for_marker_attributes_and_locale(
            request.id.marker_attributes,
            chain.get(),
        );
        let mut metadata = request.metadata;
        metadata.silent = true;
        match DataProvider::<M>::load(&provider, DataRequest { id, metadata }) {
            Ok(mut response) => {
                response.metadata.locale = Some(chain.take());
                return Ok(response);
            }
            Err(e) if e.kind != DataErrorKind::IdentifierNotFound => return Err(e),
            Err(_) if chain.get().is_unknown() => {
                return Err(DataErrorKind::IdentifierNotFound.with_req(M::INFO, request));
            }
            Err(_) => {
                chain.step();
            }
        }
    }
}

/// Gives [`Data`] the markers: `compiled` ones from the component's compiled data on every
/// target; `blob` ones from the blob when there is one, else from compiled data natively and
/// nowhere in wasm32. Natively the blob markers are also what [`export_blob`] exports, from the
/// data crates' compiled data.
macro_rules! markers {
    (
        compiled { $( $cbaked:path => $cmodule:ident [ $($cmarker:ident),* $(,)? ] )* }
        blob { $( $bbaked:path, $bdata:ident => $bmodule:ident [ $($bmarker:ident),* $(,)? ] )* }
        singletons { $( $sbaked:path, $sdata:ident => $smodule:ident [ $($smarker:ident),* $(,)? ] )* }
    ) => {
        $($(
            impl DataProvider<$cmodule::$cmarker> for Data {
                fn load(&self, request: DataRequest) -> Result<DataResponse<$cmodule::$cmarker>, DataError> {
                    $cbaked.load(request)
                }
            }
        )*)*
        markers!(@blob $( $bbaked => $bmodule [ $($bmarker),* ] )* $( $sbaked => $smodule [ $($smarker),* ] )*);

        /// What exports a blob: the data crates' compiled data of the markers a blob carries.
        #[cfg(all(feature = "intl-export", not(target_arch = "wasm32")))]
        mod source {
            use super::*;

            pub(super) struct Source;

            const _: () = {
                // The paths the data crates' implementations name.
                mod icu {
                    pub use icu_collator as collator;
                    pub use icu_collections as collections;
                    pub use icu_datetime as datetime;
                    pub use icu_decimal as decimal;
                    pub use icu_experimental as experimental;
                    pub use icu_list as list;
                    pub use icu_plurals as plurals;
                }
                // Each implementation names the one it extends without its crate.
                #[allow(unused_imports)]
                use {
                    icu_collator_data::*, icu_datetime_data::*, icu_decimal_data::*,
                    icu_experimental_data::*, icu_list_data::*,
                };
                icu_list_data::make_provider!(Source);
                $($(
                    paste::paste! { $bdata::[<impl_ $bmarker:snake>]!(Source, ITER); }
                )*)*
                // ICU4X 2.4's data crates name `std::collections::BtreeSet` where a singleton
                // lists its one identifier, so a singleton's list is written here.
                $($(
                    paste::paste! { $sdata::[<impl_ $smarker:snake>]!(Source); }
                    impl IterableDataProvider<$smodule::$smarker> for Source {
                        fn iter_ids(&self) -> Result<std::collections::BTreeSet<DataIdentifierCow<'static>>, DataError> {
                            Ok([Default::default()].into_iter().collect())
                        }
                    }
                )*)*
            };

            icu_provider::export::make_exportable_provider!(Source, [
                $($( $bmodule::$bmarker, )*)*
                $($( $smodule::$smarker, )*)*
            ]);
        }
    };
    (@blob $( $bbaked:path => $bmodule:ident [ $($bmarker:ident),* ] )*) => {
        /// The markers a blob carries.
        const BLOB_MARKERS: &[DataMarkerInfo] = &[
            $($( <$bmodule::$bmarker as DataMarker>::INFO, )*)*
        ];
        $($(
            impl DataProvider<$bmodule::$bmarker> for Data {
                fn load(&self, request: DataRequest) -> Result<DataResponse<$bmodule::$bmarker>, DataError> {
                    match &self.blob {
                        Some(blob) => from_blob(blob, request),
                        #[cfg(any(not(target_arch = "wasm32"), feature = "intl-compiled-data"))]
                        None => $bbaked.load(request),
                        #[cfg(not(any(not(target_arch = "wasm32"), feature = "intl-compiled-data")))]
                        None => Err(DataErrorKind::MarkerNotFound
                            .with_req(<$bmodule::$bmarker as DataMarker>::INFO, request)),
                    }
                }
            }
        )*)*
    };
}

use icu_calendar::provider as calendar;
use icu_collator::provider as collator;
use icu_datetime::provider::{names, range_patterns, semantic_skeletons, time_zones};
use icu_decimal::provider as decimal;
use icu_experimental::dimension::provider::currency::{
    displayname, essentials as currency, extended, fractions, no_currency, patterns, symbols,
};
use icu_experimental::dimension::provider::percent;
use icu_experimental::dimension::provider::units::{
    categorized_display_names as unit_names, essentials as unit,
};
use icu_experimental::displaynames::provider as display_names;
use icu_experimental::duration::provider as duration;
use icu_experimental::measure::provider as measure;
use icu_experimental::relativetime::provider as relative_time;
use icu_experimental::units::provider as units;
use icu_list::provider as list;
use icu_normalizer::provider as normalizer;
use icu_plurals::provider as plurals;
use icu_time::provider as time;
use icu_time::provider::iana;

markers! {
    compiled {
        icu_decimal::provider::Baked => decimal [DecimalSymbolsV1, DecimalDigitsV1]
        icu_plurals::provider::Baked => plurals [PluralsCardinalV1, PluralsOrdinalV1, PluralsRangesV1]
        icu_calendar::provider::Baked => calendar [CalendarJapaneseModernV1, CalendarPreferredV1, CalendarWeekV1]
        icu_normalizer::provider::Baked => normalizer [NormalizerNfdDataV1, NormalizerNfdTablesV1]
        icu_time::provider::Baked => time [TimezonePeriodsV1]
        icu_time::provider::Baked => iana [TimezoneIdentifiersIanaCoreV1, TimezoneIdentifiersIanaExtendedV1]
    }
    blob {
        icu_decimal::provider::Baked, icu_decimal_data => decimal [DecimalCompactLongV1, DecimalCompactShortV1]
        icu_list::provider::Baked, icu_list_data => list [ListAndV1, ListOrV1, ListUnitV1]
        icu_collator::provider::Baked, icu_collator_data => collator [
            CollationDiacriticsV1, CollationMetadataV1, CollationReorderingV1,
            CollationTailoringV1,
        ]
        icu_datetime::provider::Baked, icu_datetime_data => names [
            DatetimeNamesDayperiodV1, DatetimeNamesWeekdayV1,
            DatetimeNamesMonthBuddhistV1, DatetimeNamesMonthChineseV1, DatetimeNamesMonthCopticV1,
            DatetimeNamesMonthDangiV1, DatetimeNamesMonthEthiopianV1, DatetimeNamesMonthGregorianV1,
            DatetimeNamesMonthHebrewV1, DatetimeNamesMonthHijriV1, DatetimeNamesMonthIndianV1,
            DatetimeNamesMonthJapaneseV1, DatetimeNamesMonthPersianV1, DatetimeNamesMonthRocV1,
            DatetimeNamesYearBuddhistV1, DatetimeNamesYearChineseV1, DatetimeNamesYearCopticV1,
            DatetimeNamesYearDangiV1, DatetimeNamesYearEthiopianV1, DatetimeNamesYearGregorianV1,
            DatetimeNamesYearHebrewV1, DatetimeNamesYearHijriV1, DatetimeNamesYearIndianV1,
            DatetimeNamesYearJapaneseV1, DatetimeNamesYearPersianV1, DatetimeNamesYearRocV1,
        ]
        icu_datetime::provider::Baked, icu_datetime_data => range_patterns [
            DatetimePatternsRangeDateBuddhistV1, DatetimePatternsRangeDateChineseV1,
            DatetimePatternsRangeDateCopticV1, DatetimePatternsRangeDateDangiV1,
            DatetimePatternsRangeDateEthiopianV1, DatetimePatternsRangeDateGregorianV1,
            DatetimePatternsRangeDateHebrewV1, DatetimePatternsRangeDateHijriV1,
            DatetimePatternsRangeDateIndianV1, DatetimePatternsRangeDateJapaneseV1,
            DatetimePatternsRangeDatePersianV1, DatetimePatternsRangeDateRocV1,
            DatetimePatternsRangeGlueV1, DatetimePatternsRangeTimeV1,
        ]
        icu_datetime::provider::Baked, icu_datetime_data => semantic_skeletons [
            DatetimePatternsDateBuddhistV1, DatetimePatternsDateChineseV1,
            DatetimePatternsDateCopticV1, DatetimePatternsDateDangiV1,
            DatetimePatternsDateEthiopianV1, DatetimePatternsDateGregorianV1,
            DatetimePatternsDateHebrewV1, DatetimePatternsDateHijriV1,
            DatetimePatternsDateIndianV1, DatetimePatternsDateJapaneseV1,
            DatetimePatternsDatePersianV1, DatetimePatternsDateRocV1,
            DatetimePatternsGlueV1, DatetimePatternsTimeV1,
        ]
        icu_datetime::provider::Baked, icu_datetime_data => time_zones [
            TimezoneNamesCitiesOverrideV1, TimezoneNamesCitiesRootV1, TimezoneNamesEssentialsV1,
            TimezoneNamesGenericLongV1, TimezoneNamesGenericShortV1,
            TimezoneNamesLocationsOverrideV1, TimezoneNamesLocationsRootV1,
            TimezoneNamesSpecificLongV1, TimezoneNamesSpecificShortV1, TimezoneNamesStandardLongV1,
        ]
        icu_experimental::provider::Baked, icu_experimental_data => displayname [CurrencyDisplaynameV1]
        icu_experimental::provider::Baked, icu_experimental_data => currency [CurrencyEssentialsV1]
        icu_experimental::provider::Baked, icu_experimental_data => extended [CurrencyExtendedDataV1]
        icu_experimental::provider::Baked, icu_experimental_data => no_currency [CurrencyPatternsNoCurrencyV1]
        icu_experimental::provider::Baked, icu_experimental_data => patterns [CurrencyPatternsDataV1]
        icu_experimental::provider::Baked, icu_experimental_data => symbols [CurrencyDecimalSymbolsV1, CurrencySymbolsV1]
        icu_experimental::provider::Baked, icu_experimental_data => percent [DecimalPercentV1]
        icu_experimental::provider::Baked, icu_experimental_data => unit_names [
            UnitsNamesAreaCoreV1, UnitsNamesAreaExtendedV1, UnitsNamesAreaOutlierV1,
            UnitsNamesDurationCoreV1, UnitsNamesDurationExtendedV1, UnitsNamesDurationOutlierV1,
            UnitsNamesLengthCoreV1, UnitsNamesLengthExtendedV1, UnitsNamesLengthOutlierV1,
            UnitsNamesMassCoreV1, UnitsNamesMassExtendedV1, UnitsNamesMassOutlierV1,
            UnitsNamesVolumeCoreV1, UnitsNamesVolumeExtendedV1, UnitsNamesVolumeOutlierV1,
        ]
        icu_experimental::provider::Baked, icu_experimental_data => unit [UnitsEssentialsV1]
        icu_experimental::provider::Baked, icu_experimental_data => display_names [
            LocaleNamesLanguageV0, LocaleNamesLocaleV0, LocaleNamesRegionV0, LocaleNamesScriptV0,
            LocaleNamesVariantV0,
        ]
        icu_experimental::provider::Baked, icu_experimental_data => duration [UnitsDurationDigitalV1]
        icu_experimental::provider::Baked, icu_experimental_data => measure [UnitsIdV1]
        icu_experimental::provider::Baked, icu_experimental_data => relative_time [
            DatetimeRelativeDayLongV1, DatetimeRelativeDayNarrowV1, DatetimeRelativeDayShortV1,
            DatetimeRelativeHourLongV1, DatetimeRelativeHourNarrowV1, DatetimeRelativeHourShortV1,
            DatetimeRelativeMinuteLongV1, DatetimeRelativeMinuteNarrowV1,
            DatetimeRelativeMinuteShortV1, DatetimeRelativeMonthLongV1,
            DatetimeRelativeMonthNarrowV1, DatetimeRelativeMonthShortV1,
            DatetimeRelativeQuarterLongV1, DatetimeRelativeQuarterNarrowV1,
            DatetimeRelativeQuarterShortV1, DatetimeRelativeSecondLongV1,
            DatetimeRelativeSecondNarrowV1, DatetimeRelativeSecondShortV1,
            DatetimeRelativeWeekLongV1, DatetimeRelativeWeekNarrowV1, DatetimeRelativeWeekShortV1,
            DatetimeRelativeYearLongV1, DatetimeRelativeYearNarrowV1, DatetimeRelativeYearShortV1,
        ]
    }
    singletons {
        icu_collator::provider::Baked, icu_collator_data => collator [
            CollationJamoV1, CollationRootV1, CollationSpecialPrimariesV1,
        ]
        icu_experimental::provider::Baked, icu_experimental_data => fractions [CurrencyFractionsV1]
        icu_experimental::provider::Baked, icu_experimental_data => units [UnitsInfoV1]
    }
}

// Field sets without a field load nothing for it.
icu_provider::marker::impl_data_provider_never_marker!(Data);

/// The blob of Intl's data for `languages` and `en`, with each language's fallback parents and
/// the root: the markers a blob carries, from every locale's compiled data. Segmentation
/// dictionaries are not among them (a web build's `Segmenter` breaks words by rules).
#[cfg(all(feature = "intl-export", not(target_arch = "wasm32")))]
pub fn export_blob(languages: &[String]) -> Result<Vec<u8>, String> {
    use icu_provider_export::{DataLocaleFamily, DeduplicationStrategy, ExportDriver};

    let mut families = vec![DataLocaleFamily::without_descendants(
        icu_locale::locale!("en").into(),
    )];
    for language in languages {
        let locale = super::locale::canonical(language)
            .ok_or_else(|| format!("`{language}` is not a language tag"))?;
        families.push(DataLocaleFamily::without_descendants(DataLocale::from(
            &locale.id,
        )));
    }
    let fallbacker = icu_locale_fallback::LocaleFallbacker::new().static_to_owned();
    let driver = ExportDriver::new(
        families,
        DeduplicationStrategy::RetainBaseLanguages.into(),
        fallbacker,
    );
    let mut blob = Vec::new();
    let exporter = icu_provider_blob::export::BlobExporter::new_with_sink(Box::new(&mut blob));
    driver
        .export(&source::Source, exporter)
        .map_err(|e| format!("Intl's data does not export: {e}"))?;
    Ok(blob)
}
