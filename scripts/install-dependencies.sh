
install_rexomp_dependencies() {
  if ! command -v omp >/dev/null 2>&1; then
    echo "Installing omp..."
    curl -fsSL https://omp.sh/install | sh || echo "Could not install omp; install it from https://github.com/can1357/oh-my-pi#install"
  fi
  if ! command -v rex >/dev/null 2>&1 && [ ! -d /Applications/Rex.app ]; then
    if [ "$(uname -s)" = Darwin ]; then
      echo "Rexomp needs Rex; download it from https://www.superlogical.com/rex/docs/installation"
    else
      echo "Installing Rex..."
      curl -fsSL https://pkgs.superlogical.com/rex/install.sh | sh || echo "Could not install Rex; install it from https://www.superlogical.com/rex/docs/linux/installation"
    fi
  fi
  if [ "$(uname -s)" = Darwin ] && ! command -v ardia >/dev/null 2>&1 && [ ! -d /Applications/Ardia.app ]; then
    echo "Ardia is recommended for features that need a browser: https://ardia.dev"
  fi
  return 0
}

install_rexomp_dependencies </dev/null
