//! Hachage : encodage canonique des valeurs, hash à clé éphémère, empreinte.
//!
//! - Un n-uplet de valeurs est encodé sans ambiguïté : pour chaque valeur, un
//!   octet de type, la longueur sur 8 octets, puis les octets. Ainsi `75`,
//!   `"75"` et `75.0` diffèrent, et (`"ab"`, `"c"`) ≠ (`"a"`, `"bc"`).
//! - Les hash sont des BLAKE3 en mode clé. La clé est tirée au hasard à chaque
//!   exécution : ni les identifiants ni les valeurs n'apparaissent en clair,
//!   ni ne sont rattachables d'une exécution à l'autre. Le résultat ne dépend
//!   pas de la clé, sauf collision.
//! - Deux sous-clés distinctes séparent les domaines (n-uplets, identifiants).

use crate::config::HashBits;
use crate::input::Scalar;

/// Les clés d'une exécution.
#[derive(Clone)]
pub struct Keys {
    tuple: [u8; 32],
    identifier: [u8; 32],
}

impl Keys {
    /// Clés tirées au hasard (source du système).
    pub fn ephemeral() -> Result<Keys, String> {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(|e| format!("cannot draw a random key: {e}"))?;
        Ok(Keys::from_seed(&seed))
    }

    /// Clés dérivées d'une graine (tests).
    pub fn from_seed(seed: &[u8; 32]) -> Keys {
        Keys {
            tuple: blake3::derive_key("kspectrum v1 tuple", seed),
            identifier: blake3::derive_key("kspectrum v1 identifier", seed),
        }
    }

    /// Hash 128 bits d'un n-uplet de quasi-identifiants.
    pub fn tuple(&self, values: &[Scalar], buf: &mut Vec<u8>) -> u128 {
        encode(values, buf);
        first_128(blake3::keyed_hash(&self.tuple, buf))
    }

    /// Hash d'un identifiant (éventuellement composé), sur 64 ou 128 bits.
    pub fn identifier(&self, values: &[Scalar], bits: HashBits, buf: &mut Vec<u8>) -> u128 {
        encode(values, buf);
        let h = first_128(blake3::keyed_hash(&self.identifier, buf));
        match bits {
            HashBits::B64 => h & u128::from(u64::MAX),
            HashBits::B128 => h,
        }
    }
}

fn first_128(hash: blake3::Hash) -> u128 {
    let bytes: [u8; 16] = hash.as_bytes()[..16].try_into().expect("32 octets");
    u128::from_le_bytes(bytes)
}

/// Encodage canonique d'un n-uplet (remplace le contenu de `out`).
pub fn encode(values: &[Scalar], out: &mut Vec<u8>) {
    out.clear();
    for value in values {
        let (tag, bytes): (u8, &[u8]) = match value {
            Scalar::Null => (0, &[]),
            Scalar::Bool(false) => (1, &[0]),
            Scalar::Bool(true) => (1, &[1]),
            Scalar::Number(text) => (2, text.as_bytes()),
            Scalar::String(text) => (3, text.as_bytes()),
        };
        out.push(tag);
        out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        out.extend_from_slice(bytes);
    }
}

/// Empreinte des paramètres de mesure : 16 caractères hexadécimaux.
///
/// Elle couvre ce qui change la mesure à données égales (T, signature, mode
/// « identifiant absent », taille du hash), mais pas les quasi-identifiants ni
/// l'identifiant, qui changent légitimement entre les passages 1 et 2.
pub fn fingerprint(
    threshold: u32,
    signature: &str,
    missing_identifier: &str,
    hash_bits: u32,
) -> String {
    let canonical = format!(
        "kspectrum fingerprint v1\nthreshold={threshold}\nsignature={signature}\nmissingIdentifier={missing_identifier}\nhashBits={hash_bits}\n"
    );
    blake3::hash(canonical.as_bytes()).to_hex()[..16].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> Scalar {
        Scalar::String(v.to_owned())
    }

    fn n(v: &str) -> Scalar {
        Scalar::Number(v.to_owned())
    }

    fn enc(values: &[Scalar]) -> Vec<u8> {
        let mut buf = vec![0xAA; 3];
        encode(values, &mut buf);
        buf
    }

    #[test]
    fn encoding_is_unambiguous() {
        assert_ne!(enc(&[s("ab"), s("c")]), enc(&[s("a"), s("bc")]));
        assert_ne!(enc(&[n("75")]), enc(&[s("75")]));
        assert_ne!(enc(&[n("75")]), enc(&[n("75.0")]));
        assert_ne!(enc(&[Scalar::Null]), enc(&[s("")]));
        assert_ne!(enc(&[Scalar::Bool(true)]), enc(&[s("true")]));
        assert_ne!(enc(&[s(""), s("")]), enc(&[s("")]));
        assert_eq!(enc(&[s("a")]), [3, 1, 0, 0, 0, 0, 0, 0, 0, b'a']);
    }

    #[test]
    fn hashes_depend_on_the_key_and_the_domain() {
        let (k1, k2) = (Keys::from_seed(&[1; 32]), Keys::from_seed(&[2; 32]));
        let mut buf = Vec::new();
        let v = [s("44000")];
        assert_eq!(k1.tuple(&v, &mut buf), k1.tuple(&v, &mut buf));
        assert_ne!(k1.tuple(&v, &mut buf), k2.tuple(&v, &mut buf));
        assert_ne!(
            k1.tuple(&v, &mut buf),
            k1.identifier(&v, HashBits::B128, &mut buf)
        );
    }

    #[test]
    fn identifier_width() {
        let k = Keys::from_seed(&[3; 32]);
        let mut buf = Vec::new();
        let v = [s("p1")];
        let wide = k.identifier(&v, HashBits::B128, &mut buf);
        let narrow = k.identifier(&v, HashBits::B64, &mut buf);
        assert_eq!(narrow, wide & u128::from(u64::MAX));
        assert!(narrow <= u128::from(u64::MAX));
    }

    #[test]
    fn ephemeral_keys_differ() {
        let mut buf = Vec::new();
        let v = [s("x")];
        let a = Keys::ephemeral().unwrap().tuple(&v, &mut buf);
        let b = Keys::ephemeral().unwrap().tuple(&v, &mut buf);
        assert_ne!(a, b);
    }

    #[test]
    fn fingerprint_covers_measurement_parameters_only() {
        let base = fingerprint(10, "multiset", "isolate", 64);
        assert_eq!(base.len(), 16);
        assert!(
            base.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert_eq!(base, fingerprint(10, "multiset", "isolate", 64));
        for other in [
            fingerprint(3, "multiset", "isolate", 64),
            fingerprint(10, "set", "isolate", 64),
            fingerprint(10, "multiset", "fail", 64),
            fingerprint(10, "multiset", "isolate", 128),
        ] {
            assert_ne!(base, other);
        }
    }
}
