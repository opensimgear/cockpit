import importlib.util,json,unittest
from pathlib import Path
import subprocess
from unittest.mock import Mock, call
spec=importlib.util.spec_from_file_location('unified_native_acceptance',Path(__file__).with_name('mapping-acceptance.py'))
acceptance=importlib.util.module_from_spec(spec);spec.loader.exec_module(acceptance)
class ProfileAcceptance(unittest.TestCase):
    def test_interruption_kills_only_a_running_fixture_before_closing_stdin(self):
        service = acceptance.Service.__new__(acceptance.Service)
        service.process = Mock()
        service.process.poll.return_value = None
        service.process.wait.return_value = -9
        service.interrupt()
        self.assertEqual(service.process.mock_calls,
                         [call.poll(), call.kill(), call.wait(timeout=10), call.stdin.close()])
        service.process.reset_mock()
        service.process.poll.return_value = 1
        with self.assertRaises(AssertionError):
            service.interrupt()
        service.process.kill.assert_not_called()

    def test_service_exit_allows_the_existing_native_shutdown_grace(self):
        service = acceptance.Service.__new__(acceptance.Service)
        service.process = Mock()
        service.process.wait.return_value = 0
        service.process.poll.return_value = 0
        service.close()
        service.process.stdin.close.assert_called_once_with()
        service.process.wait.assert_called_once_with(timeout=20)
        service.process.kill.assert_not_called()

    def test_service_exit_timeout_still_fails_and_reaps_the_child(self):
        service = acceptance.Service.__new__(acceptance.Service)
        service.process = Mock()
        timeout = subprocess.TimeoutExpired('native-service', 20)
        service.process.wait.side_effect = [timeout, 0]
        service.process.poll.return_value = None
        with self.assertRaises(subprocess.TimeoutExpired) as raised:
            service.close()
        self.assertIs(raised.exception, timeout)
        service.process.kill.assert_called_once_with()
        self.assertEqual(service.process.wait.call_args_list, [call(timeout=20), call(timeout=5)])

    def test_nonzero_service_exit_is_never_successful(self):
        service = acceptance.Service.__new__(acceptance.Service)
        service.process = Mock()
        service.process.wait.return_value = 1
        service.process.poll.return_value = 1
        with self.assertRaises(AssertionError):
            service.close()
        service.process.kill.assert_not_called()

    def test_passive_visibility_keeps_platform_qualification_separate_from_activation(self):
        for host in ['win32', 'linux', 'darwin']:
            visibility = {'enabled': False, 'qualified': host == 'win32',
                          'global': {'inspected': False}}
            acceptance.assert_passive_visibility(visibility, host)
            for changed in [dict(visibility, enabled=True),
                            dict(visibility, qualified=not visibility['qualified']),
                            dict(visibility, **{'global': {'inspected': True}})]:
                with self.assertRaises(AssertionError):
                    acceptance.assert_passive_visibility(changed, host)
    def test_constant_graph_is_portable_schema2_without_provider_or_machine_assignments(self):
        document=acceptance.constant_profile()
        self.assertEqual(document['schemaVersion'],2)
        self.assertEqual(document['resources'],[])
        self.assertEqual(document['virtualOutputs'],[])
        self.assertEqual(len(document['bindings']),1)
        self.assertEqual(document['processingNodes'][0]['outputs'][0]['contract']['schema'],{'type':'boolean'})
        self.assertEqual(document['processingNodes'][0]['operation'],{'kind':'constant','value':True})
        self.assertNotIn('sourceId',json.dumps(document))
    def test_retired_negative_boundaries_fail_on_any_accidental_positive_reply(self):
        class Rejected:
            def request(self,*a,**k):return {'ok':False}
        acceptance.retired_boundaries(Rejected())
        class Accepted:
            def request(self,*a,**k):return {'ok':True}
        with self.assertRaises(AssertionError):acceptance.retired_boundaries(Accepted())
if __name__=='__main__':unittest.main()
