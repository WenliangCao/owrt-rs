set -eu
for pair in uci-O uci-V uci-N validate_data-O validate_data-N fwtool-O fwtool-N; do
  echo "$pair"
  case $pair in uci-N) cp uci input;; validate_data-N) cp uci-suite input;; fwtool-N) cp fwtool input;; esac
  sh lab.sh --sim "${pair%-*}" "${pair#*-}"
done
