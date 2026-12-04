# Spec Delta

## Purpose

Allows one opt-in connection for public plan files while keeping every other part of the app offline.

## ADDED Requirements

### Requirement: One opt-in exception

No feature SHALL open a network connection except the CMS plan file download, which runs only when the user has turned it on. The exception SHALL live in one Swift file, SHALL reach only www.cms.gov, and SHALL send no customer data.

#### Scenario: Download off
- **WHEN** network traffic is recorded while the user uses every feature with the download off
- **THEN** the app makes no connection

#### Scenario: Download on
- **WHEN** traffic is recorded with the download on
- **THEN** the only connections are HTTPS requests to www.cms.gov for the allowed paths

#### Scenario: Network code
- **WHEN** the source and locked dependencies are checked
- **THEN** network calls appear only in `swift/CmsDownload.swift`, that file names no other host, and a macOS build has no HTTP or TLS client crate

#### Scenario: Page connections
- **WHEN** the window tries to connect anywhere
- **THEN** the CSP blocks it, as before
