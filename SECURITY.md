# Politique de sécurité

## Versions prises en charge

Seule la dernière version publiée reçoit des correctifs de sécurité.

## Signaler une vulnérabilité

Ne publiez pas de vulnérabilité dans une issue publique.

Utilisez le signalement privé de GitHub : onglet **Security** du dépôt, puis
**Report a vulnerability**. Décrivez le problème, la version concernée et, si
possible, un moyen de le reproduire.

`kspectrum` traite des données personnelles. Sont notamment considérés comme
des vulnérabilités :

- un identifiant ou une valeur de quasi-identifiant écrits en clair sur le
  disque (fichiers de déversement) ou dans les logs ;
- une erreur qui sous-estime le risque de réidentification (classes fusionnées
  à tort, k surévalué) ;
- des fichiers temporaires laissés sur le disque après l'exécution.

Ne joignez jamais de données réelles à un signalement : utilisez des données
synthétiques.
