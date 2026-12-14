// Drive validate.uc directly, including its throws. Handler setup does not
// call validate('vlan') but callers of the schema machinery still can.
import { validate } from 'wifi.validate';
global.radio='radio0';
for (let row in batch) {
    let v = row.fields;
    try {
        validate(row.kind, v);
        let result = {};
        if (row.key) {
            for (let key in [ row.key, row.target ])
                if (key in v)
                    result[key] = v[key];
        } else {
            result = v;
        }
        printf('CHECK=%J\n', result);
    } catch (e) {
        printf('CHECK=null\n');
    }
}
