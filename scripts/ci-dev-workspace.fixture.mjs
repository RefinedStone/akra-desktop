export function workspaceFixture(policy) {
  const workspace = { packages: [
    { name: 'akra-ade', dir: '.', dependencies: ['akra-issue-core', 'akra-native', 'akra-verification', 'akra-verification-native'] },
    { name: 'akra-issue-core', dir: 'crates/issue-core', dependencies: [] },
    { name: 'akra-native', dir: 'crates/native', dependencies: [] },
    { name: 'akra-verification', dir: 'crates/verification', dependencies: [] },
    { name: 'akra-verification-native', dir: 'crates/verification-native', dependencies: ['akra-native', 'akra-verification'] },
  ] };
  for (const pkg of workspace.packages) {
    const root = pkg.dir === '.';
    pkg.targets = [{ kind:'lib', name:pkg.name.replaceAll('-', '_'), test:true, doctest:true,
      srcPath:root ? 'src/lib.rs' : pkg.dir + '/src/lib.rs', requiredFeatures:[] }];
    if (root) for (const name of policy.rootAfterIntegrationTargets) {
      pkg.targets.push({ kind:'test', name, srcPath:'tests/' + name + '.rs',
        test:true, doctest:false, requiredFeatures:[] });
    }
  }
  return workspace;
}
