"""Lean negative checks for exact-source runtime evidence."""
import copy, unittest
import receipts
class Receipts(unittest.TestCase):
    def test_exact_and_negative_receipts(self):
        expected={'head':'a','tree':'b','inventory':{'src':'c'},'inventory_sha256':'d'}
        reports={e:{'source':expected,'engine':e,'coverage':receipts.COVERAGE,'status':'passed'} for e in receipts.ENGINES}
        receipts.validate(expected,reports)
        for mutation in ('missing','stale','coverage'):
            with self.subTest(mutation=mutation):
                bad=copy.deepcopy(reports)
                if mutation=='missing': del bad['mysql']
                elif mutation=='stale': bad['pg']['source']['head']='old'
                else: bad['sqlite']['coverage']=[]
                with self.assertRaises(ValueError): receipts.validate(expected,bad)
if __name__=='__main__': unittest.main()
